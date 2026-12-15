use std::cell::{OnceCell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::config;
use crate::ui;

pub(crate) const TIME_FORMAT_SYSTEM: u8 = 0;
pub(crate) const TIME_FORMAT_24H: u8 = 1;
pub(crate) const TIME_FORMAT_12H: u8 = 2;

static TIME_FORMAT_MODE: AtomicU8 = AtomicU8::new(TIME_FORMAT_SYSTEM);
static AUTOPLAY_ANIMATIONS: AtomicBool = AtomicBool::new(true);
static SEND_WITH_CTRL_ENTER: AtomicBool = AtomicBool::new(false);

type TimeFormatListener = Box<dyn FnMut(bool) -> bool>;

thread_local! {
    static TIME_FORMAT_LISTENERS: RefCell<Vec<TimeFormatListener>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn time_format_mode() -> u8 {
    TIME_FORMAT_MODE.load(Ordering::Relaxed)
}

pub(crate) fn subscribe_time_format_changed<T: IsA<glib::Object>>(
    obj: &T,
    f: impl Fn(&T) + 'static,
) {
    let weak = obj.downgrade();
    TIME_FORMAT_LISTENERS.with(|listeners| {
        let mut list = listeners.borrow_mut();
        list.retain_mut(|cb| cb(false));
        list.push(Box::new(move |invoke| {
            let Some(obj) = weak.upgrade() else {
                return false;
            };
            if invoke {
                f(&obj);
            }
            true
        }));
    });
}

fn notify_time_format_listeners() {
    let mut current =
        TIME_FORMAT_LISTENERS.with(|listeners| std::mem::take(&mut *listeners.borrow_mut()));
    current.retain_mut(|cb| cb(true));
    TIME_FORMAT_LISTENERS.with(|listeners| {
        let mut list = listeners.borrow_mut();
        current.append(&mut *list);
        *list = current;
    });
}

pub(crate) fn autoplay_animations() -> bool {
    AUTOPLAY_ANIMATIONS.load(Ordering::Relaxed)
}

pub(crate) fn send_with_ctrl_enter() -> bool {
    SEND_WITH_CTRL_ENTER.load(Ordering::Relaxed)
}

fn parse_time_format(value: &str) -> u8 {
    match value {
        "24h" => TIME_FORMAT_24H,
        "12h" => TIME_FORMAT_12H,
        _ => TIME_FORMAT_SYSTEM,
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct Application {
        pub(super) window: OnceCell<glib::WeakRef<ui::Window>>,
        pub(super) settings: OnceCell<gio::Settings>,
        pub(super) font_scale_provider: OnceCell<gtk::CssProvider>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Application {
        const NAME: &'static str = "PaplApplication";
        type Type = super::Application;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for Application {}

    impl ApplicationImpl for Application {
        fn activate(&self) {
            log::debug!("GtkApplication<Application>::activate");

            let obj = self.obj();

            if let Some(window) = self.window.get() {
                window.upgrade().unwrap().present();
                return;
            }

            let window = ui::Window::new(&obj);
            self.window
                .set(window.downgrade())
                .expect("Window already set.");

            obj.main_window().present();
        }

        fn startup(&self) {
            log::debug!("GtkApplication<Application>::startup");

            log::info!("Telegram Adwaita ({})", config::APP_ID);
            log::info!("Version: {} ({})", config::VERSION, config::PROFILE);
            log::info!("Datadir: {}", config::PKGDATADIR);

            self.parent_startup();

            let obj = self.obj();

            // Set icons for shell
            gtk::Window::set_default_icon_name(config::APP_ID);

            obj.setup_gactions();
            obj.setup_automation();
            obj.setup_accels();
            obj.setup_settings();
            super::Application::setup_m4_hooks();
        }

        fn shutdown(&self) {
            crate::model::ClientManager::shutdown_tdlib_thread();
            self.parent_shutdown();
        }
    }

    impl GtkApplicationImpl for Application {}
    impl AdwApplicationImpl for Application {}
}

glib::wrapper! {
    pub(crate) struct Application(ObjectSubclass<imp::Application>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionMap, gio::ActionGroup;
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("application-id", config::APP_ID)
            .property("resource-base-path", "/io/github/mrcook1e/TelegramAdwaita/")
            .build()
    }

    fn main_window(&self) -> ui::Window {
        self.imp().window.get().unwrap().upgrade().unwrap()
    }

    pub(crate) fn maybe_main_window(&self) -> Option<ui::Window> {
        self.imp().window.get().and_then(|w| w.upgrade())
    }

    fn setup_gactions(&self) {
        // Quit
        let action_quit = gio::SimpleAction::new("quit", None);
        action_quit.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                // This is needed to trigger the delete event and saving the window state
                app.main_window().close();
                app.quit();
            }
        ));
        self.add_action(&action_quit);

        // About
        let action_about = gio::SimpleAction::new("about", None);
        action_about.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.show_about_dialog();
            }
        ));
        self.add_action(&action_about);

        // Select chat
        let action_select_chat =
            gio::SimpleAction::new("select-chat", Some(glib::VariantTy::new("(ix)").unwrap()));
        action_select_chat.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, data| {
                let (client_id, chat_id) = data.unwrap().get().unwrap();
                app.main_window().select_chat(client_id, chat_id);
            }
        ));
        self.add_action(&action_select_chat);

        // Mark chat read (used by desktop notification "Mark as Read" action button)
        let action_mark_chat_read = gio::SimpleAction::new(
            "mark-chat-read",
            Some(glib::VariantTy::new("(ixx)").unwrap()),
        );
        action_mark_chat_read.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, data| {
                if let Some((client_id, chat_id, message_id)) =
                    data.and_then(|v| v.get::<(i32, i64, i64)>())
                {
                    app.main_window()
                        .mark_chat_read(client_id, chat_id, message_id);
                }
            }
        ));
        self.add_action(&action_mark_chat_read);

        // New login on production server
        let action_new_login_production_server =
            gio::SimpleAction::new("new-login-production-server", None);
        action_new_login_production_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.main_window()
                    .client_manager_view()
                    .add_new_client(false);
            }
        ));
        self.add_action(&action_new_login_production_server);

        // New login on test server
        let action_new_login_test_server = gio::SimpleAction::new("new-login-test-server", None);
        action_new_login_test_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.main_window().client_manager_view().add_new_client(true);
            }
        ));
        self.add_action(&action_new_login_test_server);
    }

    // Sets up keyboard shortcuts
    fn setup_accels(&self) {
        self.set_accels_for_action("app.quit", &["<primary>q"]);
    }

    fn setup_settings(&self) {
        let imp = self.imp();
        let settings = gio::Settings::new(config::APP_ID);

        Self::apply_color_scheme(&settings.string("color-scheme"));
        TIME_FORMAT_MODE.store(
            parse_time_format(&settings.string("time-format")),
            Ordering::Relaxed,
        );
        AUTOPLAY_ANIMATIONS.store(settings.boolean("autoplay-animations"), Ordering::Relaxed);
        SEND_WITH_CTRL_ENTER.store(settings.boolean("send-with-ctrl-enter"), Ordering::Relaxed);

        let provider = gtk::CssProvider::new();
        Self::apply_message_font_scale(&provider, settings.int("message-font-scale"));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_USER,
            );
        }

        settings.connect_changed(Some("color-scheme"), |settings, _| {
            Self::apply_color_scheme(&settings.string("color-scheme"));
        });
        settings.connect_changed(
            Some("message-font-scale"),
            clone!(
                #[weak]
                provider,
                move |settings, _| {
                    Self::apply_message_font_scale(&provider, settings.int("message-font-scale"));
                }
            ),
        );
        settings.connect_changed(Some("time-format"), |settings, _| {
            TIME_FORMAT_MODE.store(
                parse_time_format(&settings.string("time-format")),
                Ordering::Relaxed,
            );
            notify_time_format_listeners();
        });
        settings.connect_changed(Some("autoplay-animations"), |settings, _| {
            AUTOPLAY_ANIMATIONS.store(settings.boolean("autoplay-animations"), Ordering::Relaxed);
        });
        settings.connect_changed(Some("send-with-ctrl-enter"), |settings, _| {
            SEND_WITH_CTRL_ENTER.store(settings.boolean("send-with-ctrl-enter"), Ordering::Relaxed);
        });

        let _ = imp.font_scale_provider.set(provider);
        let _ = imp.settings.set(settings);
    }

    /// Connects the M4 cross-module hooks (Deep Links ↔ Bot Keyboards ↔ Mini Apps)
    /// once at application startup.
    fn setup_m4_hooks() {
        use crate::services::link_handler;
        use crate::ui::bot_hooks::{self, BotWebAppSource};
        use crate::ui::web_app_window;

        fn resolve_session(widget: &gtk::Widget) -> Option<crate::model::ClientStateSession> {
            widget
                .ancestor(ui::Session::static_type())
                .and_downcast::<ui::Session>()
                .and_then(|s| s.model())
        }

        fn make_web_app_request(
            widget: &gtk::Widget,
            session: &crate::model::ClientStateSession,
            bot_user_id: i64,
            bot_name: String,
            chat_id: i64,
        ) -> web_app_window::WebAppRequest {
            let client = session.client_();
            let client_id = client.id();
            let session_key = client.database_info().0.directory_base_name.clone();
            let weak_widget = widget.downgrade();
            let weak_session = session.downgrade();
            web_app_window::WebAppRequest::new(client_id, session_key, bot_user_id, bot_name)
                .chat_id(chat_id)
                .on_open_telegram_link(move |url| {
                    if let (Some(w), Some(s)) = (weak_widget.upgrade(), weak_session.upgrade()) {
                        link_handler::open_url(&w, &s, url.to_owned());
                    }
                })
        }

        // Route URLs clicked on bot inline buttons through `link_handler::open_url`.
        bot_hooks::set_url_opener(|widget, url| {
            if let Some(session) = resolve_session(widget) {
                link_handler::open_url(widget, &session, url.to_owned());
            } else {
                let parent = widget.root().and_downcast::<gtk::Window>();
                link_handler::open_external_url(parent.as_ref(), url);
            }
        });

        // Route Mini App launches from bot inline/reply/menu buttons to `WebAppWindow`.
        bot_hooks::set_web_app_launcher(|widget, req| {
            let session = req.chat.session_();
            let bot_name = session
                .try_user(req.bot_user_id)
                .map(|u| {
                    let full = format!("{} {}", u.first_name(), u.last_name());
                    let trimmed = full.trim();
                    if trimmed.is_empty() {
                        req.chat.title()
                    } else {
                        trimmed.to_owned()
                    }
                })
                .unwrap_or_else(|| req.chat.title());
            let web_req = make_web_app_request(
                widget,
                &session,
                req.bot_user_id,
                bot_name,
                req.chat.id(),
            );
            match req.source {
                BotWebAppSource::KeyboardButton => {
                    web_app_window::launch_simple_web_app(widget, web_req, req.url, req.button_text);
                }
                BotWebAppSource::InlineButton { .. } | BotWebAppSource::MenuButton => {
                    web_app_window::launch_chat_web_app(widget, web_req, req.url, None, None);
                }
            }
        });

        // Route Mini App deep links (`t.me/bot/app?startapp=...`, `t.me/bot?startapp=...`, etc.).
        link_handler::set_web_app_launcher(|widget, session, req| match req {
            link_handler::WebAppRequest::Named {
                bot_user_id,
                bot_username,
                web_app_short_name,
                start_parameter,
                ..
            } => {
                let web_req = make_web_app_request(widget, session, bot_user_id, bot_username, 0);
                web_app_window::launch_web_app_link(
                    widget,
                    web_req,
                    web_app_short_name,
                    start_parameter,
                    false,
                );
            }
            link_handler::WebAppRequest::Main {
                bot_user_id,
                bot_username,
                start_parameter,
                ..
            } => {
                let web_req = make_web_app_request(widget, session, bot_user_id, bot_username, 0);
                web_app_window::launch_main_web_app(widget, web_req, start_parameter);
            }
            link_handler::WebAppRequest::Attachment {
                bot_user_id,
                bot_username,
                url,
                ..
            } => {
                let web_req = make_web_app_request(widget, session, bot_user_id, bot_username, 0);
                web_app_window::launch_chat_web_app(widget, web_req, url, None, None);
            }
        });
    }

    fn apply_color_scheme(scheme: &str) {
        let style_manager = adw::StyleManager::default();
        match scheme {
            "light" => style_manager.set_color_scheme(adw::ColorScheme::ForceLight),
            "dark" => style_manager.set_color_scheme(adw::ColorScheme::ForceDark),
            _ => style_manager.set_color_scheme(adw::ColorScheme::PreferLight),
        }
    }

    fn apply_message_font_scale(provider: &gtk::CssProvider, scale: i32) {
        let scale = scale.clamp(75, 160);
        if scale == 100 {
            provider.load_from_string("");
        } else {
            let css = format!(
                "messagebubble messagelabel, .message-entry textview {{ font-size: {scale}%; }}"
            );
            provider.load_from_string(&css);
        }
    }

    fn show_about_dialog(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Telegram Adwaita")
            .application_icon(config::APP_ID)
            .version(config::VERSION)
            .website("https://github.com/mrcook1e-ai/telegram-adwaita")
            .issue_url("https://github.com/mrcook1e-ai/telegram-adwaita/issues")
            .developer_name(gettext("Telegram Adwaita developers"))
            .copyright("© 2021–2023 Marco Melorio")
            .license_type(gtk::License::Gpl30)
            .developers([
                "Karol Lademan https://github.com/karl0d",
                "Marco Melorio (orig. author) https://github.com/melix99",
                "Marcus Behrendt https://github.com/marhkb",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .designers([
                "Marco Melorio https://github.com/melix99",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .artists([
                "Mateus Santos https://github.com/swyknox",
                "noëlle https://github.com/jannuary",
            ])
            .build();

        about.add_acknowledgement_section(
            Some(&gettext("Sponsors")),
            &["Alisson Lauffer", "Jordan Maris"],
        );
        about.add_legal_section(
            "Maps",
            Some(&gettext(
                "<span size=\"small\">Map data by \
                <a href=\"https://www.openstreetmap.org\">OpenStreetMap</a> \
                and contributors</span>",
            )),
            gtk::License::Custom,
            Some(&gettext(
                "OpenStreetMap® is open data, licensed under the \
                <a href=\"https://opendatacommons.org/licenses/odbl\">\
                Open Data Commons Open Database License </a> (ODbL) by the \
                <a href=\"https://osmfoundation.org\">OpenStreetMap Foundation</a> (OSMF).",
            )),
        );

        about.present(Some(&self.main_window()));
    }
}
