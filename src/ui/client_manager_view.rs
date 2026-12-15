use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::ui;
use crate::utils;
use crate::APPLICATION_OPTS;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::ClientManagerView)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/client_manager_view.ui")]
    pub(crate) struct ClientManagerView {
        pub(super) settings: utils::AppSettings,
        #[property(get, nullable)]
        pub(super) client_manager: model::ClientManager,
        /// The client from `client_manager` we currently show to the user
        #[property(get, set = Self::set_active_client, explicit_notify)]
        pub(super) active_client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) last_used_session: RefCell<Option<String>>,
        /// The view currently shown for `active_client`, kept typed so that
        /// `select_chat` can reach its `ui::Session` without walking the widget tree.
        pub(super) active_view: RefCell<Option<ui::ClientView>>,
        #[template_child]
        pub(super) animated_bin: TemplateChild<ui::AnimatedBin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientManagerView {
        const NAME: &'static str = "PaplClientManagerView";
        type Type = super::ClientManagerView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ClientManagerView {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            self.client_manager.connect_client_removed(clone!(
                #[weak]
                obj,
                move |_, client| {
                    if Some(client) == obj.active_client().as_ref() {
                        obj.restore_last_session()
                    }
                }
            ));

            obj.restore_last_session();
        }

        fn dispose(&self) {
            self.active_view.replace(None);
            self.animated_bin.unparent();
        }
    }

    impl WidgetImpl for ClientManagerView {}

    #[gtk::template_callbacks]
    impl ClientManagerView {
        fn set_active_client(&self, client: &model::Client) {
            let obj = &*self.obj();

            let old_active_client = obj.active_client();
            if old_active_client.as_ref() == Some(client) {
                return;
            }

            if let Some(client) = old_active_client {
                client.set_active(false);
                utils::spawn(async move {
                    client.set_online(false).await;
                });
            }

            self.active_client.set(Some(client));
            obj.notify_active_client();
        }

        #[template_callback]
        fn on_notify_active_client(&self) {
            let obj = &*self.obj();

            let Some(client) = obj.active_client() else {
                self.active_view.replace(None);
                return;
            };

            client.set_active(true);
            obj.set_active_client_online();

            if client.is_logged_in() {
                if let Err(e) = self.settings.set_string(
                    "last-used-session",
                    &client.database_info().0.directory_base_name,
                ) {
                    log::warn!("Could not save setting 'last-used-session': {e}");
                }
            }

            let view = ui::ClientView::from(&client);
            self.animated_bin.set_child(&view);
            self.active_view.replace(Some(view));
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientManagerView(ObjectSubclass<imp::ClientManagerView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ClientManagerView {
    pub(crate) fn add_new_client(&self, use_test_dc: bool) {
        self.set_active_client(self.client_manager().add_new_client(use_test_dc));
    }

    fn restore_last_session(&self) {
        let imp = self.imp();

        let active_client = imp.client_manager.first_client().and_then(|first_client| {
            let directory_base_name = imp.settings.string("last-used-session");
            imp.client_manager
                .client_by_directory_base_name(directory_base_name.as_str())
                .or(Some(first_client))
        });

        match active_client {
            Some(client) => self.set_active_client(&client),
            None => self.add_new_client(APPLICATION_OPTS.get().is_some_and(|opts| opts.test_dc)),
        }
    }

    /// Sets the online status for the active logged in client. This will be called from the
    /// application `Window` when its active state has changed.
    pub(crate) fn set_active_client_online(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Some(client) = obj.active_client() {
                    let is_active = obj
                        .root()
                        .and_downcast::<gtk::Window>()
                        .is_some_and(|window| window.is_active());
                    client.set_online(is_active).await;
                }
            }
        ));
    }

    /// The client of `client_manager` with the given TDLib client id.
    fn client_by_id(&self, client_id: ClientId) -> Option<model::Client> {
        let manager = self.client_manager();
        (0..manager.n_items())
            .filter_map(|position| manager.item(position).and_downcast::<model::Client>())
            .find(|client| client.id() == client_id)
    }

    /// The `ui::Session` of the active account, if it is logged in.
    pub(crate) fn active_session(&self) -> Option<ui::Session> {
        self.imp()
            .active_view
            .borrow()
            .as_ref()
            .and_then(ui::ClientView::session)
    }

    /// Opens `chat_id` of the account `client_id`, e.g. when a desktop notification is
    /// clicked. A background account is switched to first, so its chat can be shown.
    pub(crate) fn select_chat(&self, client_id: ClientId, chat_id: ChatId) {
        let Some(client) = self.client_by_id(client_id) else {
            log::warn!("Cannot select chat {chat_id}: no account with client id {client_id}");
            return;
        };

        if self.active_client().as_ref() != Some(&client) {
            // Builds the account's `ClientView` (and its `Session`) synchronously.
            self.set_active_client(&client);
        }

        match self.active_session() {
            Some(session) => session.select_chat(chat_id),
            None => log::warn!(
                "Cannot select chat {chat_id}: account with client id {client_id} is not logged in"
            ),
        }
    }
}
