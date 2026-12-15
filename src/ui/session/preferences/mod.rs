mod account;
mod appearance;
mod data;
mod folders;
mod form_kit;
mod hub;
mod notifications;
mod privacy;
mod proxy;
mod security_devices;

use std::cell::OnceCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use crate::config;
use crate::model;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct PreferencesDialog {
        pub(super) session: OnceCell<ui::Session>,
        pub(super) toast_overlay: OnceCell<adw::ToastOverlay>,
        pub(super) nav_view: OnceCell<adw::NavigationView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PreferencesDialog {
        const NAME: &'static str = "PaplPreferencesDialog";
        type Type = super::PreferencesDialog;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for PreferencesDialog {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<ui::Session>("session")
                    .construct_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "session" => self.session.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "session" => obj.session().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.set_title(&gettext("Settings"));
            obj.set_content_width(540);
            obj.set_content_height(700);

            let nav_view = adw::NavigationView::new();
            nav_view.add(&hub::build_hub_page(&obj));

            let toast_overlay = adw::ToastOverlay::new();
            toast_overlay.set_child(Some(&nav_view));
            obj.set_child(Some(&toast_overlay));

            let _ = self.nav_view.set(nav_view);
            let _ = self.toast_overlay.set(toast_overlay);
        }
    }

    impl WidgetImpl for PreferencesDialog {}
    impl AdwDialogImpl for PreferencesDialog {}
}

glib::wrapper! {
    pub(crate) struct PreferencesDialog(ObjectSubclass<imp::PreferencesDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl PreferencesDialog {
    pub(crate) fn new(session: &ui::Session) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    pub(crate) fn session(&self) -> &ui::Session {
        self.imp().session.get().unwrap()
    }

    pub(crate) fn session_model(&self) -> Option<model::ClientStateSession> {
        self.session().model()
    }

    pub(crate) fn client_id(&self) -> Option<i32> {
        self.session_model().map(|m| m.client_().id())
    }

    pub(crate) fn settings(&self) -> gio::Settings {
        gio::Settings::new(config::APP_ID)
    }

    pub(crate) fn add_toast(&self, toast: adw::Toast) {
        if let Some(overlay) = self.imp().toast_overlay.get() {
            overlay.add_toast(toast);
        }
    }

    pub(crate) fn show_toast(&self, message: &str) {
        self.add_toast(adw::Toast::new(message));
    }

    pub(crate) fn show_error_toast(&self, context: &str, err: &tdlib::types::Error) {
        log::warn!("{context}: {err:?}");
        let msg = if err.message.is_empty() {
            format!("{context} (error {})", err.code)
        } else {
            format!("{context}: {}", err.message)
        };
        self.show_toast(&msg);
    }

    pub(crate) fn push_subpage(&self, page: &adw::NavigationPage) {
        if let Some(nav_view) = self.imp().nav_view.get() {
            nav_view.push(page);
        }
    }

    pub(crate) fn pop_subpage(&self) -> bool {
        self.imp()
            .nav_view
            .get()
            .is_some_and(|nav_view| nav_view.pop())
    }

    /// Deep-link / action compatibility: navigates directly to a named settings section.
    pub(crate) fn set_visible_page_name(&self, name: &str) {
        self.open_section(name);
    }

    pub(super) fn open_section(&self, name: &str) {
        let (title, page) = match name {
            "account" => (gettext("Account"), account::build_page(self)),
            "notifications" => (gettext("Notifications"), notifications::build_page(self)),
            "privacy" => (gettext("Privacy and Security"), privacy::build_page(self)),
            "devices" => {
                let page = adw::PreferencesPage::new();
                page.add(&security_devices::build_security_group(self));
                (gettext("Devices"), page)
            }
            "data" => (gettext("Data and Storage"), data::build_page(self)),
            "folders" => (gettext("Chat Folders"), folders::build_page(self)),
            "proxy" => {
                let page = adw::PreferencesPage::new();
                page.add(&proxy::build_proxy_group(self));
                (gettext("Network and Proxy"), page)
            }
            "appearance" => (gettext("General Settings"), appearance::build_page(self)),
            _ => return,
        };
        self.push_preferences_subpage(&title, &page);
    }

    /// Wraps an `adw::PreferencesPage` in an `adw::NavigationPage` with a header bar
    /// and pushes it onto the preferences dialog's navigation stack.
    pub(crate) fn push_preferences_subpage(
        &self,
        title: &str,
        page: &adw::PreferencesPage,
    ) -> adw::NavigationPage {
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(page));

        let nav_page = adw::NavigationPage::builder()
            .title(title)
            .child(&toolbar)
            .build();
        self.push_subpage(&nav_page);
        nav_page
    }

    /// Wraps any widget in an `adw::NavigationPage` with a header bar and pushes it
    /// onto the preferences dialog's navigation stack.
    pub(crate) fn push_widget_subpage(
        &self,
        title: &str,
        widget: &impl IsA<gtk::Widget>,
    ) -> adw::NavigationPage {
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(widget));

        let nav_page = adw::NavigationPage::builder()
            .title(title)
            .child(&toolbar)
            .build();
        self.push_subpage(&nav_page);
        nav_page
    }
}
