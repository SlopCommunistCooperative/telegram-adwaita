mod background;
pub(crate) mod bot_commands;
pub(crate) mod bot_hooks;
mod chat_action_bar;
mod chat_history;
mod chat_history_row;
mod chat_info;
pub(crate) mod choose_chats_dialog;
mod event_row;
pub(crate) mod forum_topics;
pub(crate) mod forward_dialog;
pub(crate) mod inline_results_bar;
pub(crate) mod media_player_bar;
pub(crate) mod media_viewer;
pub(crate) mod message_row;
pub(crate) mod pinned_bar;
pub(crate) mod reply_keyboard;
pub(crate) mod search_bar;
mod send_media_window;
pub(crate) mod web_app_bridge;
pub(crate) mod web_app_window;

use std::sync::OnceLock;

use adw::subclass::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::background::Background;
pub(crate) use self::chat_action_bar::ChatActionBar;
pub(crate) use self::chat_history::ChatHistory;
pub(crate) use self::chat_history_row::ChatHistoryRow;
pub(crate) use self::chat_info::ChatInfoWindow;
pub(crate) use self::event_row::EventRow;
pub(crate) use self::forum_topics::message_topic_from_id;
pub(crate) use self::forum_topics::ForumTopicsBar;
pub(crate) use self::forum_topics::ForumTopicsDialog;
pub(crate) use self::forward_dialog::copy_message_link;
pub(crate) use self::forward_dialog::ForwardDialog;
pub(crate) use self::inline_results_bar::InlineResultsBar;
pub(crate) use self::media_player_bar::MediaPlayerBar;
pub(crate) use self::media_viewer::MediaViewer;
pub(crate) use self::message_row::MediaPicture;
pub(crate) use self::message_row::MessageAlbum;
pub(crate) use self::message_row::MessageAudio;
pub(crate) use self::message_row::MessageBase;
pub(crate) use self::message_row::MessageBaseExt;
pub(crate) use self::message_row::MessageBaseImpl;
pub(crate) use self::message_row::MessageBubble;
pub(crate) use self::message_row::MessageChecklist;
pub(crate) use self::message_row::MessageContact;
pub(crate) use self::message_row::MessageDice;
pub(crate) use self::message_row::MessageDocument;
pub(crate) use self::message_row::MessageDocumentStatusIndicator;
pub(crate) use self::message_row::MessageIndicators;
pub(crate) use self::message_row::MessageLabel;
pub(crate) use self::message_row::MessageLocation;
pub(crate) use self::message_row::MessagePhoto;
pub(crate) use self::message_row::MessagePoll;
pub(crate) use self::message_row::MessageReactionsBar;
pub(crate) use self::message_row::MessageReply;
pub(crate) use self::message_row::MessageSticker;
pub(crate) use self::message_row::MessageText;
pub(crate) use self::message_row::MessageVenue;
pub(crate) use self::message_row::MessageVideo;
pub(crate) use self::message_row::MessageVideoNote;
pub(crate) use self::message_row::MessageVoiceNote;
pub(crate) use self::message_row::Row as MessageRow;
pub(crate) use self::pinned_bar::PinnedMessageBar;
pub(crate) use self::search_bar::ChatSearchBar;
pub(crate) use self::send_media_window::SendMediaWindow;
use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/mod.ui")]
    pub(crate) struct Content {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) opened_chat: glib::WeakRef<model::Chat>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) unselected_chat_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) chat_history: TemplateChild<ChatHistory>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Content {
        const NAME: &'static str = "Content";
        type Type = super::Content;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Content {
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
                "chat" => {
                    let chat = value.get().unwrap();
                    obj.set_chat(chat);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().close_opened_chat();
        }
    }

    impl WidgetImpl for Content {
        fn map(&self) {
            self.parent_map();

            if let Some(chat) = self.obj().chat() {
                self.obj().ensure_chat_opened(&chat);
            }
        }

        fn unmap(&self) {
            self.obj().close_opened_chat();
            self.parent_unmap();
        }
    }
    impl BinImpl for Content {}
}

glib::wrapper! {
    pub(crate) struct Content(ObjectSubclass<imp::Content>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Content {
    fn default() -> Self {
        Self::new()
    }
}

impl Content {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().chat_history.handle_paste_action();
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    #[cfg(feature = "showcase")]
    pub(crate) fn chat_history(&self) -> ChatHistory {
        self.imp().chat_history.get()
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        // Always close the previously opened chat before opening the next one.
        self.close_opened_chat();

        let imp = self.imp();
        if chat.is_some() {
            imp.stack.set_visible_child(&imp.chat_history.get());
        } else {
            imp.stack.set_visible_child(&imp.unselected_chat_view.get());
        }

        imp.chat.set(chat);

        if let Some(chat) = chat {
            if self.is_mapped() {
                self.ensure_chat_opened(chat);
            }
        }

        self.notify("chat");
    }

    fn ensure_chat_opened(&self, chat: &model::Chat) {
        let imp = self.imp();
        if imp.opened_chat.upgrade().as_ref() == Some(chat) {
            return;
        }

        self.close_opened_chat();
        chat.open_chat();
        imp.opened_chat.set(Some(chat));
    }

    fn close_opened_chat(&self) {
        let imp = self.imp();
        if let Some(opened) = imp.opened_chat.upgrade() {
            opened.close_chat();
        }
        imp.opened_chat.set(None);
    }
}
