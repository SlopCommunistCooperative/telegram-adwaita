mod account;
mod appearance;
mod data;
mod folders;
mod form_kit;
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
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PreferencesDialog {
        const NAME: &'static str = "PaplPreferencesDialog";
        type Type = super::PreferencesDialog;
        type ParentType = adw::PreferencesDialog;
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
            obj.set_title(&gettext("Preferences"));
            obj.set_content_width(820);
            obj.set_content_height(700);
            obj.set_search_enabled(true);

            obj.add(&account::build_page(&obj));
            obj.add(&notifications::build_page(&obj));
            obj.add(&privacy::build_page(&obj));
            obj.add(&data::build_page(&obj));
            obj.add(&folders::build_page(&obj));
            obj.add(&appearance::build_page(&obj));
        }
    }

    impl WidgetImpl for PreferencesDialog {}
    impl AdwDialogImpl for PreferencesDialog {}
    impl PreferencesDialogImpl for PreferencesDialog {}
}

glib::wrapper! {
    pub(crate) struct PreferencesDialog(ObjectSubclass<imp::PreferencesDialog>)
        @extends gtk::Widget, adw::Dialog, adw::PreferencesDialog,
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
    #[allow(dead_code)]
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
