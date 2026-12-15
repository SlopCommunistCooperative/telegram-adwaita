mod contacts_window;
mod content;
pub(crate) mod player_stream;
mod preferences;
mod row;
mod sidebar;
mod switcher;

use std::cell::Cell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::CompositeTemplate;

pub(crate) use self::contacts_window::ContactsWindow;
pub(crate) use self::contacts_window::Row as ContactRow;
pub(crate) use self::content::bot_hooks;
pub(crate) use self::content::copy_message_link;
pub(crate) use self::content::message_topic_from_id;
#[allow(unused_imports)]
pub(crate) use self::content::web_app_bridge;
pub(crate) use self::content::web_app_window;
pub(crate) use self::content::Background;
pub(crate) use self::content::ChatActionBar;
pub(crate) use self::content::ChatHistory;
pub(crate) use self::content::ChatHistoryRow;
pub(crate) use self::content::ChatInfoWindow;
pub(crate) use self::content::ChatSearchBar;
pub(crate) use self::content::Content;
pub(crate) use self::content::EventRow;
pub(crate) use self::content::ForumTopicsBar;
pub(crate) use self::content::ForumTopicsDialog;
pub(crate) use self::content::ForwardDialog;
pub(crate) use self::content::InlineResultsBar;
pub(crate) use self::content::MediaPicture;
pub(crate) use self::content::MediaPlayerBar;
pub(crate) use self::content::MediaViewer;
pub(crate) use self::content::MessageAlbum;
pub(crate) use self::content::MessageAudio;
pub(crate) use self::content::MessageBase;
pub(crate) use self::content::MessageBaseExt;
pub(crate) use self::content::MessageBaseImpl;
pub(crate) use self::content::MessageBubble;
pub(crate) use self::content::MessageChecklist;
pub(crate) use self::content::MessageContact;
pub(crate) use self::content::MessageDice;
pub(crate) use self::content::MessageDocument;
pub(crate) use self::content::MessageDocumentStatusIndicator;
pub(crate) use self::content::MessageIndicators;
pub(crate) use self::content::MessageLabel;
pub(crate) use self::content::MessageLocation;
pub(crate) use self::content::MessagePhoto;
pub(crate) use self::content::MessagePoll;
pub(crate) use self::content::MessageReactionsBar;
pub(crate) use self::content::MessageReply;
pub(crate) use self::content::MessageRow;
pub(crate) use self::content::MessageSticker;
pub(crate) use self::content::MessageText;
pub(crate) use self::content::MessageVenue;
pub(crate) use self::content::MessageVideo;
pub(crate) use self::content::MessageVideoNote;
pub(crate) use self::content::MessageVoiceNote;
pub(crate) use self::content::PinnedMessageBar;
pub(crate) use self::content::SendMediaWindow;
pub(crate) use self::player_stream::PlayerStream;
pub(crate) use self::preferences::PreferencesDialog;
pub(crate) use self::row::Row;
pub(crate) use self::sidebar::Avatar as SidebarAvatar;
pub(crate) use self::sidebar::ChatFolderBar as SidebarChatFolderBar;
pub(crate) use self::sidebar::ChatFolderIcon as SidebarChatFolderIcon;
pub(crate) use self::sidebar::ChatFolderRow as SidebarChatFolderRow;
pub(crate) use self::sidebar::ChatFolderSelection as SidebarChatFolderSelection;
pub(crate) use self::sidebar::ChatList as SidebarChatList;
pub(crate) use self::sidebar::MiniThumbnail as SidebarMiniThumbnail;
pub(crate) use self::sidebar::Row as SidebarRow;
pub(crate) use self::sidebar::Search as SidebarSearch;
pub(crate) use self::sidebar::SearchItemRow as SidebarSearchItemRow;
pub(crate) use self::sidebar::SearchRow as SidebarSearchRow;
pub(crate) use self::sidebar::SearchSection as SidebarSearchSection;
pub(crate) use self::sidebar::SearchSectionRow as SidebarSearchSectionRow;
pub(crate) use self::sidebar::SearchSectionType as SidebarSearchSectionType;
pub(crate) use self::sidebar::Selection as SidebarSelection;
pub(crate) use self::sidebar::Sidebar;
pub(crate) use self::switcher::Switcher;
use crate::model;
use crate::types::ChatId;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/mod.ui")]
    pub(crate) struct Session {
        pub(super) model: glib::WeakRef<model::ClientStateSession>,
        /// Bumped by every `select_chat` so a slow chat lookup can't override a newer selection.
        pub(super) select_generation: Cell<u64>,
        #[template_child]
        pub(super) split_view: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub(super) sidebar: TemplateChild<ui::Sidebar>,
        #[template_child]
        pub(super) content: TemplateChild<ui::Content>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Session {
        const NAME: &'static str = "Session";
        type Type = super::Session;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.add_binding_action(
                gdk::Key::comma,
                gdk::ModifierType::CONTROL_MASK,
                "session.show-preferences",
            );
            klass.install_action("session.show-preferences", None, move |widget, _, _| {
                widget.show_preferences(None);
            });
            klass.install_action("session.show-profile", None, move |widget, _, _| {
                widget.show_preferences(Some("account"));
            });
            klass.install_action(
                "session.show-folders-preferences",
                None,
                move |widget, _, _| {
                    widget.show_preferences(Some("folders"));
                },
            );
            klass.install_action("session.open-saved-messages", None, move |widget, _, _| {
                widget.open_saved_messages();
            });
            klass.install_action("session.show-contacts", None, move |widget, _, _| {
                widget.show_contacts();
            });

            klass.add_binding_action(
                gdk::Key::F,
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
                "session.begin-chats-search",
            );
            klass.install_action("session.begin-chats-search", None, |widget, _, _| {
                widget.begin_chats_search();
            });

            klass.add_binding_action(
                gdk::Key::v,
                gdk::ModifierType::CONTROL_MASK,
                "session.paste",
            );
            klass.install_action("session.paste", None, move |widget, _, _| {
                widget.handle_paste_action();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Session {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ClientStateSession>("model")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "model" => self.model.set(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "model" => self.obj().model().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            // Any selection of a chat (chat list, search, contacts, links, notifications)
            // must reveal the content page when the split view is collapsed.
            let split_view = self.split_view.downgrade();
            self.sidebar.connect_selected_chat_notify(move |sidebar| {
                if sidebar.selected_chat().is_none() {
                    return;
                }
                if let Some(split_view) = split_view.upgrade() {
                    if split_view.is_collapsed() {
                        split_view.set_show_content(true);
                    }
                }
            });
        }
    }

    impl WidgetImpl for Session {}
    impl BinImpl for Session {}
}

glib::wrapper! {
    pub(crate) struct Session(ObjectSubclass<imp::Session>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&model::ClientStateSession> for Session {
    fn from(model: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("model", model).build()
    }
}

impl Session {
    pub(crate) fn model(&self) -> Option<model::ClientStateSession> {
        self.imp().model.upgrade()
    }

    /// Selects the chat `id`, which may also be the id of a user (e.g. from the contacts),
    /// whose private chat is then created.
    pub(crate) fn select_chat(&self, id: ChatId) {
        let imp = self.imp();
        let generation = imp.select_generation.get().wrapping_add(1);
        imp.select_generation.set(generation);

        let Some(model) = self.model() else {
            log::warn!("Cannot select chat {id}: the session is gone");
            return;
        };

        if let Some(chat) = model.try_chat(id) {
            self.show_chat(&chat);
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let chat_id = match model.resolve_or_create_private_chat(id).await {
                    Ok(chat_id) => Some(chat_id),
                    Err(e) => {
                        log::warn!("Failed to open chat {id}: {e:?}");
                        None
                    }
                };

                // A newer selection, or another account, took over while we waited.
                if obj.imp().select_generation.get() != generation
                    || obj.model().as_ref() != Some(&model)
                {
                    return;
                }
                let Some(chat_id) = chat_id else {
                    return;
                };
                match model.try_chat(chat_id) {
                    Some(chat) => obj.show_chat(&chat),
                    None => log::warn!("Chat {chat_id} is not known to the session yet"),
                }
            }
        ));
    }

    fn show_chat(&self, chat: &model::Chat) {
        let imp = self.imp();
        imp.sidebar.set_selected_chat(Some(chat));
        imp.split_view.set_show_content(true);
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().content.handle_paste_action();
    }

    pub(crate) fn begin_chats_search(&self) {
        let imp = self.imp();
        imp.split_view.set_show_content(false);
        imp.sidebar.begin_chats_search();
    }

    pub(crate) fn show_contacts(&self) {
        let parent = self.root().and_then(|r| r.downcast().ok());
        let contacts = ui::ContactsWindow::new(parent.as_ref(), self.clone());

        contacts.connect_contact_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, user_id| {
                obj.select_chat(user_id);
            }
        ));

        contacts.present();
    }

    pub(crate) fn show_preferences(&self, page: Option<&str>) {
        let preferences = ui::PreferencesDialog::new(self);
        if let Some(page) = page {
            preferences.set_visible_page_name(page);
        }
        preferences.present(Some(self));
    }

    #[cfg(feature = "showcase")]
    pub(crate) fn content(&self) -> ui::Content {
        self.imp().content.get()
    }

    #[cfg(feature = "showcase")]
    pub(crate) fn show_preferences_dialog(&self, page: Option<&str>) -> ui::PreferencesDialog {
        let preferences = ui::PreferencesDialog::new(self);
        if let Some(page) = page {
            preferences.set_visible_page_name(page);
        }
        preferences.present(Some(self));
        preferences
    }

    pub(crate) fn open_saved_messages(&self) {
        if let Some(me) = self.model().and_then(|m| m.me()) {
            let my_id = me.id();
            if my_id != 0 {
                self.select_chat(my_id);
            }
        }
    }
}
