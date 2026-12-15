//! Telegram Mini Apps (a.k.a. Web Apps) host window.
//!
//! The window embeds a `webkit6::WebView` (WebKitGTK 6.0) and implements the desktop side of
//! the Mini Apps JS bridge: the page talks to us through
//! `window.TelegramWebviewProxy.postEvent(eventType, eventData)` and we answer with
//! `Telegram.WebView.receiveEvent(eventType, eventData)` (see [`super::web_app_bridge`] for the
//! pure, unit-tested parts of that protocol).
//!
//! # Launching
//!
//! Callers build a [`WebAppRequest`] (client, bot, optional hook for `t.me` links) and use one
//! of the `launch_*` helpers, which resolve the URL through TDLib and present the window:
//!
//! * [`launch_chat_web_app`]   – `openWebApp` (attachment menu / inline button / menu button),
//!   the window calls `closeWebApp(launch_id)` when it is closed;
//! * [`launch_main_web_app`]   – `getMainWebApp` (bot profile "Open App");
//! * [`launch_simple_web_app`] – `getWebAppUrl` for reply keyboard `WebApp` buttons; the
//!   `web_app_data_send` event is forwarded with `sendWebAppData` and closes the window;
//! * [`launch_web_app_link`]   – `getWebAppLinkUrl` (`t.me/<bot>/<app>` direct links).
//!
//! Without the `webapps` cargo feature the launch helpers only show a toast.

// The launch API is wired up by the callers (chat action bar, link handler, …).
#![allow(dead_code)]

use std::rc::Rc;

use gtk::prelude::*;

#[cfg(feature = "webapps")]
use self::webkit_impl::launch_impl;

#[cfg(feature = "webapps")]
#[allow(unused_imports)]
pub(crate) use self::webkit_impl::current_palette;
#[cfg(feature = "webapps")]
#[allow(unused_imports)]
pub(crate) use self::webkit_impl::current_theme_parameters;
#[cfg(feature = "webapps")]
#[allow(unused_imports)]
pub(crate) use self::webkit_impl::WebAppWindow;

/// Everything the window needs to know about the bot being opened.
#[derive(Clone)]
pub(crate) struct WebAppRequest {
    /// TDLib client id of the account.
    pub(crate) client_id: i32,
    /// Stable, filesystem-safe identifier of the account (e.g. its own user id). It isolates
    /// cookies/localStorage and the Device/Secure storage between accounts.
    pub(crate) session_key: String,
    pub(crate) bot_user_id: i64,
    /// Name shown in the title bar and dialogs.
    pub(crate) bot_name: String,
    /// Chat the Mini App is launched from (`0` if none).
    pub(crate) chat_id: i64,
    /// Called with `https://t.me/...` / `tg://...` links the Mini App wants to open
    /// (`web_app_open_tg_link`, `web_app_open_link`, navigations). When `None` links are
    /// handed to the system browser.
    pub(crate) open_telegram_link: Option<Rc<dyn Fn(&str)>>,
}

impl WebAppRequest {
    pub(crate) fn new(
        client_id: i32,
        session_key: impl Into<String>,
        bot_user_id: i64,
        bot_name: impl Into<String>,
    ) -> Self {
        Self {
            client_id,
            session_key: session_key.into(),
            bot_user_id,
            bot_name: bot_name.into(),
            chat_id: 0,
            open_telegram_link: None,
        }
    }

    pub(crate) fn chat_id(mut self, chat_id: i64) -> Self {
        self.chat_id = chat_id;
        self
    }

    pub(crate) fn on_open_telegram_link(mut self, f: impl Fn(&str) + 'static) -> Self {
        self.open_telegram_link = Some(Rc::new(f));
        self
    }
}

impl std::fmt::Debug for WebAppRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebAppRequest")
            .field("client_id", &self.client_id)
            .field("session_key", &self.session_key)
            .field("bot_user_id", &self.bot_user_id)
            .field("chat_id", &self.chat_id)
            .finish_non_exhaustive()
    }
}

/// How the URL of the Mini App is obtained from TDLib.
#[derive(Debug, Clone)]
pub(crate) enum LaunchSource {
    Chat {
        url: String,
        topic_id: Option<tdlib::enums::MessageTopic>,
        reply_to: Option<tdlib::enums::InputMessageReplyTo>,
    },
    Main {
        start_parameter: String,
    },
    Simple {
        url: String,
        button_text: String,
    },
    Link {
        short_name: String,
        start_parameter: String,
        allow_write_access: bool,
    },
}

/// Opens a Mini App from an attachment menu entry, menu button or inline keyboard button.
pub(crate) fn launch_chat_web_app(
    parent: &impl IsA<gtk::Widget>,
    request: WebAppRequest,
    url: impl Into<String>,
    topic_id: Option<tdlib::enums::MessageTopic>,
    reply_to: Option<tdlib::enums::InputMessageReplyTo>,
) {
    launch(
        parent,
        request,
        LaunchSource::Chat {
            url: url.into(),
            topic_id,
            reply_to,
        },
    );
}

/// Opens the main Mini App of a bot.
pub(crate) fn launch_main_web_app(
    parent: &impl IsA<gtk::Widget>,
    request: WebAppRequest,
    start_parameter: impl Into<String>,
) {
    launch(
        parent,
        request,
        LaunchSource::Main {
            start_parameter: start_parameter.into(),
        },
    );
}

/// Opens the Mini App behind a reply keyboard `WebApp` button; `web_app_data_send` is sent to
/// the bot as a service message labelled with `button_text`.
pub(crate) fn launch_simple_web_app(
    parent: &impl IsA<gtk::Widget>,
    request: WebAppRequest,
    url: impl Into<String>,
    button_text: impl Into<String>,
) {
    launch(
        parent,
        request,
        LaunchSource::Simple {
            url: url.into(),
            button_text: button_text.into(),
        },
    );
}

/// Opens a Mini App from a `t.me/<bot>/<short_name>?startapp=<start_parameter>` link.
pub(crate) fn launch_web_app_link(
    parent: &impl IsA<gtk::Widget>,
    request: WebAppRequest,
    short_name: impl Into<String>,
    start_parameter: impl Into<String>,
    allow_write_access: bool,
) {
    launch(
        parent,
        request,
        LaunchSource::Link {
            short_name: short_name.into(),
            start_parameter: start_parameter.into(),
            allow_write_access,
        },
    );
}

fn launch(parent: &impl IsA<gtk::Widget>, request: WebAppRequest, source: LaunchSource) {
    #[cfg(feature = "webapps")]
    {
        launch_impl(parent.upcast_ref(), request, source);
    }

    #[cfg(not(feature = "webapps"))]
    {
        let _ = (request, source);
        crate::utils::show_toast(
            parent.upcast_ref::<gtk::Widget>(),
            gettextrs::gettext("Mini Apps are not available in this build"),
        );
    }
}

#[cfg(feature = "webapps")]
mod webkit_impl {
    use std::cell::OnceCell;
    use std::cell::RefCell;
    use std::sync::atomic::AtomicU32;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use adw::prelude::*;
    use adw::subclass::prelude::*;
    use gettextrs::gettext;
    use glib::clone;
    use gtk::gdk;
    use gtk::gio;
    use gtk::glib;
    use serde_json::json;
    use serde_json::Value;
    use webkit6::prelude::*;

    use super::LaunchSource;
    use super::WebAppRequest;
    use crate::i18n::gettext_f;
    use crate::ui::session::content::web_app_bridge as bridge;
    use crate::ui::session::content::web_app_bridge::BridgeMessage;
    use crate::ui::session::content::web_app_bridge::ButtonPosition;
    use crate::ui::session::content::web_app_bridge::ButtonState;
    use crate::ui::session::content::web_app_bridge::ColorSpec;
    use crate::ui::session::content::web_app_bridge::NavigationDecision;
    use crate::ui::session::content::web_app_bridge::PopupButtonKind;
    use crate::ui::session::content::web_app_bridge::Rgb;
    use crate::ui::session::content::web_app_bridge::ThemePalette;
    use crate::ui::session::content::web_app_bridge::WindowColors;
    use crate::utils;
    use crate::web_app_storage::WebAppStorage;

    /// Name reported to TDLib (becomes `tgWebAppPlatform`/application name of the Mini App).
    const APPLICATION_NAME: &str = "telegram_adwaita";

    static NEXT_WINDOW_ID: AtomicU32 = AtomicU32::new(1);

    thread_local! {
        static NETWORK_SESSIONS: RefCell<std::collections::HashMap<String, webkit6::NetworkSession>> =
            RefCell::new(std::collections::HashMap::new());
    }

    // ─── Theme ───────────────────────────────────────────────────────────────────────────

    fn rgb_from_gdk(color: &gdk::RGBA) -> Rgb {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgb(channel(color.red()), channel(color.green()), channel(color.blue()))
    }

    fn rgba(color: Rgb) -> gdk::RGBA {
        gdk::RGBA::new(
            color.0 as f32 / 255.0,
            color.1 as f32 / 255.0,
            color.2 as f32 / 255.0,
            1.0,
        )
    }

    /// The Adwaita light/dark palette, with the user's accent color for buttons.
    pub(crate) fn current_palette() -> ThemePalette {
        let style_manager = adw::StyleManager::default();
        ThemePalette::for_dark(style_manager.is_dark())
            .with_button(rgb_from_gdk(&style_manager.accent_color_rgba()))
    }

    /// TDLib `ThemeParameters` for the current Adwaita colors.
    pub(crate) fn current_theme_parameters() -> tdlib::types::ThemeParameters {
        current_palette().to_tdlib()
    }

    fn open_parameters(
        mode: tdlib::enums::WebAppOpenMode,
    ) -> tdlib::types::WebAppOpenParameters {
        tdlib::types::WebAppOpenParameters {
            theme: Some(current_theme_parameters()),
            application_name: APPLICATION_NAME.to_owned(),
            mode: Some(mode),
        }
    }

    // ─── Launching ───────────────────────────────────────────────────────────────────────

    struct Resolved {
        url: String,
        launch_id: Option<i64>,
        send_data_button: Option<String>,
        mode: tdlib::enums::WebAppOpenMode,
    }

    async fn resolve(request: &WebAppRequest, source: LaunchSource) -> Result<Resolved, String> {
        use tdlib::enums::WebAppOpenMode;

        let client_id = request.client_id;
        let params = open_parameters(WebAppOpenMode::FullSize);

        match source {
            LaunchSource::Chat {
                url,
                topic_id,
                reply_to,
            } => {
                let tdlib::enums::WebAppInfo::WebAppInfo(info) = tdlib::functions::open_web_app(
                    request.chat_id,
                    request.bot_user_id,
                    url,
                    topic_id,
                    reply_to,
                    params,
                    client_id,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(Resolved {
                    url: info.url,
                    launch_id: Some(info.launch_id),
                    send_data_button: None,
                    mode: WebAppOpenMode::FullSize,
                })
            }
            LaunchSource::Main { start_parameter } => {
                let tdlib::enums::MainWebApp::MainWebApp(app) = tdlib::functions::get_main_web_app(
                    request.chat_id,
                    request.bot_user_id,
                    start_parameter,
                    params,
                    client_id,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(Resolved {
                    url: app.url,
                    launch_id: None,
                    send_data_button: None,
                    mode: app.mode,
                })
            }
            LaunchSource::Simple { url, button_text } => {
                let tdlib::enums::HttpUrl::HttpUrl(http_url) =
                    tdlib::functions::get_web_app_url(request.bot_user_id, url, params, client_id)
                        .await
                        .map_err(|e| e.message)?;

                Ok(Resolved {
                    url: http_url.url,
                    launch_id: None,
                    send_data_button: Some(button_text),
                    mode: WebAppOpenMode::FullSize,
                })
            }
            LaunchSource::Link {
                short_name,
                start_parameter,
                allow_write_access,
            } => {
                let tdlib::enums::HttpUrl::HttpUrl(http_url) =
                    tdlib::functions::get_web_app_link_url(
                        request.chat_id,
                        request.bot_user_id,
                        short_name,
                        start_parameter,
                        allow_write_access,
                        params,
                        client_id,
                    )
                    .await
                    .map_err(|e| e.message)?;

                Ok(Resolved {
                    url: http_url.url,
                    launch_id: None,
                    send_data_button: None,
                    mode: WebAppOpenMode::FullSize,
                })
            }
        }
    }

    /// Marker file recording that the user accepted the third-party Mini App warning for a bot.
    const ACCEPTED_FILE: &str = "accepted";

    fn bot_data_dir(session_key: &str, bot_user_id: i64) -> std::path::PathBuf {
        let key = crate::web_app_storage::sanitize_path_component(session_key);
        utils::data_dir()
            .join("webapps")
            .join(key)
            .join(format!("bot-{bot_user_id}"))
    }

    async fn accept_bot(parent: Option<&gtk::Widget>, request: &WebAppRequest) -> bool {
        let dir = bot_data_dir(&request.session_key, request.bot_user_id);
        let marker = dir.join(ACCEPTED_FILE);
        if marker.exists() {
            return true;
        }
        let Some(parent) = parent else {
            return true;
        };

        let dialog = adw::AlertDialog::builder()
            .heading(gettext_f("Open {bot}?", &[("bot", &request.bot_name)]))
            .body(gettext(
                "This Mini App is made by a third party, not by Telegram. It will receive your \
                 name, username, language, and theme colors, and can store isolated data for this bot.",
            ))
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
        dialog.set_default_response(Some("open"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);

        if dialog.choose_future(Some(parent)).await != "open" {
            return false;
        }
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&marker, b"")) {
            log::warn!(
                "Could not record Mini App consent for bot {}: {e}",
                request.bot_user_id
            );
        }
        true
    }

    pub(super) fn launch_impl(parent: &gtk::Widget, request: WebAppRequest, source: LaunchSource) {
        let parent = parent.downgrade();

        utils::spawn(async move {
            let parent_widget = parent.upgrade();
            if !accept_bot(parent_widget.as_ref(), &request).await {
                return;
            }

            let result = resolve(&request, source).await;
            let parent = parent.upgrade();

            match result {
                Ok(resolved) => {
                    let window = WebAppWindow::new(request, resolved);
                    if let Some(root) = parent
                        .as_ref()
                        .and_then(|p| p.root())
                        .and_then(|r| r.downcast::<gtk::Window>().ok())
                    {
                        window.set_transient_for(Some(&root));
                    }
                    window.present();
                }
                Err(message) => {
                    log::warn!("Could not open Mini App: {message}");
                    if let Some(parent) = parent {
                        utils::show_toast(&parent, message);
                    }
                }
            }
        });
    }

    // ─── WebKit plumbing ─────────────────────────────────────────────────────────────────

    /// One persistent, isolated `NetworkSession` (cookies, localStorage, cache) per (account, bot).
    fn network_session(session_key: &str, bot_user_id: i64) -> webkit6::NetworkSession {
        let map_key = format!(
            "{}:{}",
            crate::web_app_storage::sanitize_path_component(session_key),
            bot_user_id
        );

        NETWORK_SESSIONS.with(|sessions| {
            sessions
                .borrow_mut()
                .entry(map_key)
                .or_insert_with(|| {
                    let base = bot_data_dir(session_key, bot_user_id);
                    let data = base.join("web-data");
                    let cache = base.join("web-cache");
                    for dir in [&data, &cache] {
                        if let Err(e) = std::fs::create_dir_all(dir) {
                            log::warn!("Could not create {dir:?}: {e}");
                        }
                    }

                    webkit6::NetworkSession::new(data.to_str(), cache.to_str())
                })
                .clone()
        })
    }

    fn open_uri_externally(window: &impl IsA<gtk::Window>, uri: &str) {
        gtk::UriLauncher::new(uri).launch(Some(window), gio::Cancellable::NONE, |res| {
            if let Err(e) = res {
                // Dismissing the launcher dialog is not an error worth reporting.
                if !e.matches(gtk::DialogError::Dismissed) {
                    log::warn!("Could not open link: {e}");
                }
            }
        });
    }

    // ─── Window state ────────────────────────────────────────────────────────────────────

    struct Config {
        request: WebAppRequest,
        send_data_button: Option<String>,
    }

    #[derive(Default)]
    struct State {
        launch_id: Option<i64>,
        closed: bool,
        force_close: bool,
        close_confirmation: bool,
        back_visible: bool,
        settings_visible: bool,
        header_color: Option<ColorSpec>,
        background_color: Option<ColorSpec>,
        bottom_bar_color: Option<ColorSpec>,
        main: ButtonState,
        secondary: ButtonState,
        attachment_bot: Option<tdlib::types::AttachmentMenuBot>,
        clipboard_allowed: bool,
        popup_open: bool,
        phone_pending: bool,
        write_access_pending: bool,
        viewport_generation: u32,
        style_handlers: Vec<glib::SignalHandlerId>,
    }

    struct Widgets {
        webview: webkit6::WebView,
        back_button: gtk::Button,
        menu: gio::Menu,
        toast_overlay: adw::ToastOverlay,
        loading: gtk::Spinner,
        bottom_bar: gtk::Box,
        main_button: gtk::Button,
        main_label: gtk::Label,
        main_spinner: gtk::Spinner,
        secondary_button: gtk::Button,
        secondary_label: gtk::Label,
        secondary_spinner: gtk::Spinner,
        css_provider: gtk::CssProvider,
        css_class: String,
        storage: WebAppStorage,
    }

    mod imp {
        use super::*;

        #[derive(Default)]
        pub(crate) struct WebAppWindow {
            pub(super) config: OnceCell<Config>,
            pub(super) widgets: OnceCell<Widgets>,
            pub(super) state: RefCell<State>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for WebAppWindow {
            const NAME: &'static str = "PaplWebAppWindow";
            type Type = super::WebAppWindow;
            type ParentType = adw::Window;
        }

        impl ObjectImpl for WebAppWindow {}
        impl WidgetImpl for WebAppWindow {}
        impl WindowImpl for WebAppWindow {
            fn close_request(&self) -> glib::Propagation {
                let obj = self.obj();

                if obj.needs_close_confirmation() {
                    obj.confirm_close();
                    return glib::Propagation::Stop;
                }

                obj.finalize_close();
                self.parent_close_request()
            }
        }
        impl AdwWindowImpl for WebAppWindow {}
    }

    glib::wrapper! {
        pub(crate) struct WebAppWindow(ObjectSubclass<imp::WebAppWindow>)
            @extends gtk::Widget, gtk::Window, adw::Window,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
    }

    impl WebAppWindow {
        fn new(request: WebAppRequest, resolved: Resolved) -> Self {
            let obj: Self = glib::Object::new();

            let _ = obj.imp().config.set(Config {
                request,
                send_data_button: resolved.send_data_button.clone(),
            });
            obj.imp().state.borrow_mut().launch_id = resolved.launch_id;

            obj.build_ui(&resolved);
            obj.connect_signals();
            obj.apply_colors();
            obj.update_buttons();
            obj.update_menu();
            obj.fetch_attachment_bot();

            // Mark it as loading before the first byte arrives.
            obj.widgets().webview.load_uri(&resolved.url);

            if matches!(resolved.mode, tdlib::enums::WebAppOpenMode::FullScreen) {
                obj.fullscreen();
            }

            obj
        }

        fn config(&self) -> &Config {
            self.imp().config.get().expect("config is set in new()")
        }

        fn widgets(&self) -> &Widgets {
            self.imp().widgets.get().expect("widgets are built in new()")
        }

        fn bot_name(&self) -> &str {
            &self.config().request.bot_name
        }

        // ─── UI construction ─────────────────────────────────────────────────────────────

        fn build_ui(&self, resolved: &Resolved) {
            let config = self.config();
            let request = &config.request;

            self.set_title(Some(&request.bot_name));
            self.set_destroy_with_parent(true);
            let height = if matches!(resolved.mode, tdlib::enums::WebAppOpenMode::Compact) {
                520
            } else {
                680
            };
            self.set_default_size(420, height);
            self.set_size_request(320, 360);

            // Per-window CSS scope.
            let css_class = format!("webapp-{}", NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed));
            self.add_css_class(&css_class);
            let css_provider = gtk::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(
                    &display,
                    &css_provider,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }

            // WebView with an isolated per-account network session.
            let content_manager = webkit6::UserContentManager::new();
            content_manager.add_script(&webkit6::UserScript::new(
                bridge::PROXY_SCRIPT,
                webkit6::UserContentInjectedFrames::TopFrame,
                webkit6::UserScriptInjectionTime::Start,
                &[],
                &[],
            ));
            content_manager.register_script_message_handler(bridge::MESSAGE_HANDLER, None);

            let settings = webkit6::Settings::new();
            settings.set_enable_javascript(true);
            settings.set_enable_developer_extras(false);
            settings.set_enable_write_console_messages_to_stdout(false);
            settings.set_enable_media_stream(true);
            settings.set_enable_webrtc(true);
            settings.set_javascript_can_access_clipboard(false);

            let webview = webkit6::WebView::builder()
                .network_session(&network_session(&request.session_key, request.bot_user_id))
                .user_content_manager(&content_manager)
                .settings(&settings)
                .hexpand(true)
                .vexpand(true)
                .build();

            let loading = gtk::Spinner::builder()
                .spinning(true)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .width_request(32)
                .height_request(32)
                .build();

            let overlay = gtk::Overlay::new();
            overlay.add_css_class("webapp-content");
            overlay.set_child(Some(&webview));
            overlay.add_overlay(&loading);

            // Header bar.
            let title = adw::WindowTitle::new(&request.bot_name, &gettext("Mini App"));
            let header = adw::HeaderBar::new();
            header.set_title_widget(Some(&title));

            let back_button = gtk::Button::builder()
                .icon_name("go-previous-symbolic")
                .tooltip_text(gettext("Back"))
                .visible(false)
                .build();
            header.pack_start(&back_button);

            let detach_button = gtk::Button::builder()
                .icon_name("window-new-symbolic")
                .tooltip_text(gettext("Open in Standalone Window"))
                .build();
            detach_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |btn| {
                    obj.set_transient_for(gtk::Window::NONE);
                    obj.set_destroy_with_parent(false);
                    btn.set_visible(false);
                    obj.present();
                }
            ));

            let menu = gio::Menu::new();
            let menu_button = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .menu_model(&menu)
                .primary(true)
                .tooltip_text(gettext("Main Menu"))
                .build();
            header.pack_end(&menu_button);
            header.pack_end(&detach_button);

            // Bottom bar with the Main/Secondary buttons.
            let (main_button, main_label, main_spinner) = Self::build_bar_button("webapp-main-button");
            main_button.add_css_class("suggested-action");
            let (secondary_button, secondary_label, secondary_spinner) =
                Self::build_bar_button("webapp-secondary-button");

            let bottom_bar = gtk::Box::builder()
                .spacing(8)
                .homogeneous(true)
                .margin_top(8)
                .margin_bottom(8)
                .margin_start(8)
                .margin_end(8)
                .visible(false)
                .build();
            bottom_bar.add_css_class("webapp-bottom-bar");
            bottom_bar.append(&main_button);
            bottom_bar.append(&secondary_button);

            let toolbar_view = adw::ToolbarView::new();
            toolbar_view.add_top_bar(&header);
            toolbar_view.set_content(Some(&overlay));
            toolbar_view.add_bottom_bar(&bottom_bar);

            let toast_overlay = adw::ToastOverlay::new();
            toast_overlay.set_child(Some(&toolbar_view));
            self.set_content(Some(&toast_overlay));

            let storage = WebAppStorage::for_bot(&request.session_key, request.bot_user_id);

            let widgets = Widgets {
                webview,
                back_button,
                menu,
                toast_overlay,
                loading,
                bottom_bar,
                main_button,
                main_label,
                main_spinner,
                secondary_button,
                secondary_label,
                secondary_spinner,
                css_provider,
                css_class,
                storage,
            };
            if self.imp().widgets.set(widgets).is_err() {
                unreachable!("build_ui is called once");
            }
        }

        fn build_bar_button(css_class: &str) -> (gtk::Button, gtk::Label, gtk::Spinner) {
            let label = gtk::Label::builder()
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            let spinner = gtk::Spinner::builder().visible(false).build();

            let content = gtk::Box::builder()
                .spacing(8)
                .halign(gtk::Align::Center)
                .build();
            content.append(&spinner);
            content.append(&label);

            let button = gtk::Button::builder()
                .child(&content)
                .hexpand(true)
                .visible(false)
                .build();
            button.add_css_class(css_class);

            (button, label, spinner)
        }

        // ─── Signal wiring ───────────────────────────────────────────────────────────────

        fn connect_signals(&self) {
            let widgets = self.widgets();
            let webview = &widgets.webview;

            // JS → Rust bridge.
            let content_manager = webview
                .user_content_manager()
                .expect("WebView always has a user content manager");
            content_manager.connect_script_message_received(
                Some(bridge::MESSAGE_HANDLER),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, value| {
                        if value.is_string() {
                            obj.handle_raw_message(&value.to_str());
                        }
                    }
                ),
            );

            webview.connect_load_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, event| {
                    if event == webkit6::LoadEvent::Finished {
                        obj.on_load_finished();
                    }
                }
            ));

            webview.connect_decide_policy(clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                false,
                move |_, decision, decision_type| obj.on_decide_policy(decision, decision_type)
            ));

            webview.connect_create(clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                None,
                move |_, action| {
                    // `window.open()` / `target=_blank`: never create another WebView, route
                    // the link instead.
                    let uri = action
                        .request()
                        .and_then(|request| request.uri())
                        .map(|uri| uri.to_string());
                    if let Some(uri) = uri {
                        obj.route_navigation(&uri, true);
                    }
                    None
                }
            ));

            webview.connect_permission_request(clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                false,
                move |_, request| {
                    obj.on_permission_request(request);
                    true
                }
            ));

            // Header / menu actions.
            widgets.back_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.post_event("back_button_pressed", json!({}))
            ));

            let actions = gio::SimpleActionGroup::new();
            let add_action = |name: &str, f: Box<dyn Fn(&Self)>| {
                let action = gio::SimpleAction::new(name, None);
                action.connect_activate(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| f(&obj)
                ));
                actions.add_action(&action);
            };
            add_action("reload", Box::new(|obj| obj.widgets().webview.reload()));
            add_action(
                "settings",
                Box::new(|obj| obj.post_event("settings_button_pressed", json!({}))),
            );
            add_action("toggle-attachment", Box::new(|obj| obj.toggle_attachment_bot()));
            add_action("close", Box::new(|obj| obj.close()));
            self.insert_action_group("webapp", Some(&actions));

            // Bottom bar buttons.
            widgets.main_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    if obj.imp().state.borrow().main.is_clickable() {
                        obj.post_event("main_button_pressed", json!({}));
                    }
                }
            ));
            widgets.secondary_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    if obj.imp().state.borrow().secondary.is_clickable() {
                        obj.post_event("secondary_button_pressed", json!({}));
                    }
                }
            ));

            // Window state events.
            self.connect_is_active_notify(|obj| {
                obj.post_event("visibility_changed", json!({ "is_visible": obj.is_active() }));
            });
            self.connect_fullscreened_notify(|obj| {
                obj.post_event(
                    "fullscreen_changed",
                    json!({ "is_fullscreen": obj.is_fullscreen() }),
                );
            });

            // Viewport changes: the surface emits `layout` whenever the window is resized.
            self.connect_realize(|obj| {
                if let Some(surface) = obj.surface() {
                    let weak = obj.downgrade();
                    surface.connect_layout(move |_, _, _| {
                        if let Some(obj) = weak.upgrade() {
                            obj.on_resized();
                        }
                    });
                }
            });

            // Follow the Adwaita light/dark preference and accent color live.
            let style_manager = adw::StyleManager::default();
            let dark_id = style_manager.connect_dark_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.on_theme_changed()
            ));
            let accent_id = style_manager.connect_accent_color_rgba_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.on_theme_changed()
            ));
            self.imp()
                .state
                .borrow_mut()
                .style_handlers
                .extend([dark_id, accent_id]);
        }

        // ─── Rust → JS ───────────────────────────────────────────────────────────────────

        fn post_event(&self, event_type: &str, data: Value) {
            if self.imp().state.borrow().closed {
                return;
            }
            let Some(widgets) = self.imp().widgets.get() else {
                return;
            };

            let script = bridge::receive_event_script(event_type, &data);
            widgets.webview.evaluate_javascript(
                &script,
                None,
                None,
                gio::Cancellable::NONE,
                |_| {},
            );
        }

        fn post_theme(&self) {
            self.post_event(
                "theme_changed",
                current_palette().theme_changed_payload(),
            );
        }

        fn post_viewport(&self, stable: bool) {
            let webview = &self.widgets().webview;
            self.post_event(
                "viewport_changed",
                bridge::viewport_payload(webview.width() as f64, webview.height() as f64, stable),
            );
        }

        fn post_safe_areas(&self) {
            self.post_event("safe_area_changed", bridge::zero_insets_payload());
            self.post_event("content_safe_area_changed", bridge::zero_insets_payload());
        }

        fn toast(&self, title: &str) {
            self.widgets().toast_overlay.add_toast(
                adw::Toast::builder()
                    .title(title)
                    .timeout(3)
                    .priority(adw::ToastPriority::High)
                    .build(),
            );
        }

        // ─── Event handlers ──────────────────────────────────────────────────────────────

        fn on_load_finished(&self) {
            let widgets = self.widgets();
            widgets.loading.set_spinning(false);
            widgets.loading.set_visible(false);

            self.post_viewport(true);
            self.post_safe_areas();
            self.post_theme();
        }

        fn on_resized(&self) {
            self.post_viewport(false);

            // Report a stable state once the user stops resizing.
            let generation = {
                let mut state = self.imp().state.borrow_mut();
                state.viewport_generation = state.viewport_generation.wrapping_add(1);
                state.viewport_generation
            };
            glib::timeout_add_local_once(
                Duration::from_millis(200),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move || {
                        if obj.imp().state.borrow().viewport_generation == generation {
                            obj.post_viewport(true);
                        }
                    }
                ),
            );
        }

        fn on_theme_changed(&self) {
            self.post_theme();
            self.apply_colors();
        }

        fn on_decide_policy(
            &self,
            decision: &webkit6::PolicyDecision,
            decision_type: webkit6::PolicyDecisionType,
        ) -> bool {
            let new_window = match decision_type {
                webkit6::PolicyDecisionType::NavigationAction => false,
                webkit6::PolicyDecisionType::NewWindowAction => true,
                _ => return false,
            };

            let Some(uri) = decision
                .downcast_ref::<webkit6::NavigationPolicyDecision>()
                .and_then(|d| d.navigation_action())
                .and_then(|action| action.request())
                .and_then(|request| request.uri())
            else {
                return false;
            };

            match bridge::classify_navigation(&uri, new_window) {
                NavigationDecision::Allow => false,
                other => {
                    decision.ignore();
                    self.apply_navigation(other);
                    true
                }
            }
        }

        fn route_navigation(&self, uri: &str, new_window: bool) {
            self.apply_navigation(bridge::classify_navigation(uri, new_window));
        }

        fn apply_navigation(&self, decision: NavigationDecision) {
            match decision {
                NavigationDecision::Allow | NavigationDecision::Block => {}
                NavigationDecision::OpenTelegram(url) => self.open_telegram_link(&url),
                NavigationDecision::OpenExternal(url) => open_uri_externally(self, &url),
            }
        }

        fn open_telegram_link(&self, url: &str) {
            match &self.config().request.open_telegram_link {
                Some(hook) => hook(url),
                None => {
                    if bridge::is_http_url(url) {
                        open_uri_externally(self, url);
                    } else {
                        log::info!("No handler for Telegram link {url}");
                    }
                }
            }
        }

        fn on_permission_request(&self, request: &webkit6::PermissionRequest) {
            let bot = self.bot_name().to_owned();

            let (heading, body) = if let Some(media) =
                request.downcast_ref::<webkit6::UserMediaPermissionRequest>()
            {
                let body = match (media.is_for_video_device(), media.is_for_audio_device()) {
                    (true, true) => gettext_f(
                        "Allow {bot} to use your camera and microphone?",
                        &[("bot", &bot)],
                    ),
                    (false, true) => {
                        gettext_f("Allow {bot} to use your microphone?", &[("bot", &bot)])
                    }
                    _ => gettext_f("Allow {bot} to use your camera?", &[("bot", &bot)]),
                };
                (gettext("Allow Access?"), body)
            } else if request.is::<webkit6::GeolocationPermissionRequest>() {
                (
                    gettext("Share Location?"),
                    gettext_f("Allow {bot} to access your location?", &[("bot", &bot)]),
                )
            } else if request.is::<webkit6::DeviceInfoPermissionRequest>() {
                (
                    gettext("Allow Access?"),
                    gettext_f(
                        "Allow {bot} to see which cameras and microphones are available?",
                        &[("bot", &bot)],
                    ),
                )
            } else {
                // Notifications, clipboard, pointer lock, … are not offered to Mini Apps.
                request.deny();
                return;
            };

            let request = request.clone();
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    // Dismissing the dialog denies the request.
                    if obj.confirm(&heading, &body, &gettext("_Allow"), false).await {
                        request.allow();
                    } else {
                        request.deny();
                    }
                }
            ));
        }

        // ─── Dialog helper ───────────────────────────────────────────────────────────────

        /// Shows a confirmation dialog; `false` if cancelled or dismissed.
        async fn confirm(
            &self,
            heading: &str,
            body: &str,
            confirm_label: &str,
            destructive: bool,
        ) -> bool {
            let dialog = adw::AlertDialog::builder()
                .heading(heading)
                .body(body)
                .build();
            dialog.add_responses(&[
                ("cancel", &gettext("_Cancel")),
                ("confirm", confirm_label),
            ]);
            dialog.set_close_response("cancel");
            dialog.set_default_response(Some(if destructive { "cancel" } else { "confirm" }));
            dialog.set_response_appearance(
                "confirm",
                if destructive {
                    adw::ResponseAppearance::Destructive
                } else {
                    adw::ResponseAppearance::Suggested
                },
            );

            dialog.choose_future(Some(self)).await == "confirm"
        }

        // ─── Bridge dispatch ─────────────────────────────────────────────────────────────

        fn handle_raw_message(&self, raw: &str) {
            match bridge::parse_bridge_message(raw) {
                Some(message) => self.handle_event(message),
                None => log::debug!("Ignoring malformed Mini App message"),
            }
        }

        fn handle_event(&self, message: BridgeMessage) {
            let event = message.event_type.as_str();
            let data = &message.data;
            log::trace!("Mini App event {event}");

            if let Some((kind, op)) = bridge::storage_event_kind(event) {
                if let Some((answer, payload)) =
                    bridge::handle_storage_event(&self.widgets().storage, kind, op, data)
                {
                    self.post_event(answer, payload);
                }
                return;
            }

            if let Some((answer, payload)) = bridge::unsupported_feature_response(event) {
                self.post_event(answer, payload);
                return;
            }

            if bridge::is_ignored_event(event) {
                return;
            }

            match event {
                "web_app_ready" => {
                    let widgets = self.widgets();
                    widgets.loading.set_spinning(false);
                    widgets.loading.set_visible(false);
                }
                "web_app_close" => self.force_close(),
                "web_app_data_send" => self.handle_data_send(&message),
                "web_app_setup_closing_behavior" => {
                    self.imp().state.borrow_mut().close_confirmation =
                        message.bool("need_confirmation").unwrap_or(false);
                }
                "web_app_setup_main_button" => {
                    self.imp().state.borrow_mut().main = ButtonState::parse(data);
                    self.update_buttons();
                    self.apply_colors();
                }
                "web_app_setup_secondary_button" => {
                    self.imp().state.borrow_mut().secondary = ButtonState::parse(data);
                    self.update_buttons();
                    self.apply_colors();
                }
                "web_app_setup_back_button" => {
                    let visible = message.bool("is_visible").unwrap_or(false);
                    self.imp().state.borrow_mut().back_visible = visible;
                    self.widgets().back_button.set_visible(visible);
                }
                "web_app_setup_settings_button" => {
                    self.imp().state.borrow_mut().settings_visible =
                        message.bool("is_visible").unwrap_or(false);
                    self.update_menu();
                }
                "web_app_request_theme" => self.post_theme(),
                "web_app_request_viewport" => self.post_viewport(true),
                "web_app_request_safe_area" => {
                    self.post_event("safe_area_changed", bridge::zero_insets_payload())
                }
                "web_app_request_content_safe_area" => {
                    self.post_event("content_safe_area_changed", bridge::zero_insets_payload())
                }
                "web_app_set_header_color" => {
                    self.imp().state.borrow_mut().header_color = bridge::parse_color_spec(data);
                    self.apply_colors();
                }
                "web_app_set_background_color" => {
                    self.imp().state.borrow_mut().background_color =
                        bridge::parse_color_spec(data);
                    self.apply_colors();
                }
                "web_app_set_bottom_bar_color" => {
                    self.imp().state.borrow_mut().bottom_bar_color =
                        bridge::parse_color_spec(data);
                    self.apply_colors();
                }
                "web_app_request_fullscreen" => {
                    if self.is_fullscreen() {
                        self.post_event("fullscreen_failed", json!({ "error": "ALREADY_FULLSCREEN" }));
                    } else {
                        self.fullscreen();
                    }
                }
                "web_app_exit_fullscreen" => self.unfullscreen(),
                "web_app_open_link" => {
                    if let Some(url) = message.str("url") {
                        self.open_link(url);
                    }
                }
                "web_app_open_tg_link" => {
                    if let Some(url) = message.str("path_full").and_then(bridge::tg_link_from_path)
                    {
                        self.open_telegram_link(&url);
                    }
                }
                "web_app_open_popup" => self.open_popup(data),
                "web_app_open_invoice" => {
                    // Payments are not supported yet; tell the app instead of leaving it hanging.
                    let slug = message.str("slug").unwrap_or_default();
                    self.post_event("invoice_closed", json!({ "slug": slug, "status": "failed" }));
                }
                "web_app_invoke_custom_method" => self.invoke_custom_method(data),
                "web_app_request_write_access" => self.request_write_access(),
                "web_app_request_phone" => self.request_phone(),
                "web_app_read_text_from_clipboard" => self.read_clipboard(data),
                "web_app_request_file_download" => self.request_file_download(&message),
                other => log::debug!("Unhandled Mini App event {other}"),
            }
        }

        fn force_close(&self) {
            self.imp().state.borrow_mut().force_close = true;
            self.close();
        }

        fn open_link(&self, url: &str) {
            if bridge::is_telegram_link(url) {
                self.open_telegram_link(url);
            } else if bridge::is_http_url(url) {
                open_uri_externally(self, url);
            } else {
                log::warn!("Refusing to open non-http(s) Mini App link");
            }
        }

        // ─── Closing ─────────────────────────────────────────────────────────────────────

        fn needs_close_confirmation(&self) -> bool {
            let state = self.imp().state.borrow();
            state.close_confirmation && !state.force_close && !state.closed
        }

        fn confirm_close(&self) {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let confirmed = obj
                        .confirm(
                            &gettext("Close Mini App?"),
                            &gettext("Changes that you made may not be saved."),
                            &gettext("_Close"),
                            true,
                        )
                        .await;
                    if confirmed {
                        obj.force_close();
                    }
                }
            ));
        }

        /// Releases everything tied to the lifetime of the window. Runs once.
        fn finalize_close(&self) {
            let (launch_id, handlers) = {
                let mut state = self.imp().state.borrow_mut();
                if state.closed {
                    return;
                }
                state.closed = true;
                (state.launch_id.take(), std::mem::take(&mut state.style_handlers))
            };

            let style_manager = adw::StyleManager::default();
            for handler in handlers {
                style_manager.disconnect(handler);
            }

            if let Some(widgets) = self.imp().widgets.get() {
                if let Some(display) = gdk::Display::default() {
                    gtk::style_context_remove_provider_for_display(&display, &widgets.css_provider);
                }
            }

            if let Some(launch_id) = launch_id {
                let client_id = self.config().request.client_id;
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::close_web_app(launch_id, client_id).await {
                        log::warn!("closeWebApp failed: {}", e.message);
                    }
                });
            }
        }

        // ─── Colors & bottom bar ─────────────────────────────────────────────────────────

        fn apply_colors(&self) {
            let widgets = self.widgets();
            let palette = current_palette();
            let state = self.imp().state.borrow();

            let resolve = |spec: &Option<ColorSpec>| spec.as_ref().and_then(|s| s.resolve(&palette));
            let colors = WindowColors {
                header: resolve(&state.header_color),
                background: resolve(&state.background_color),
                bottom_bar: resolve(&state.bottom_bar_color),
                main_button: state.main.color,
                main_button_text: state.main.text_color,
                secondary_button: state.secondary.color,
                secondary_button_text: state.secondary.text_color,
            };

            widgets
                .css_provider
                .load_from_string(&colors.to_css(&widgets.css_class));
            widgets
                .webview
                .set_background_color(&rgba(colors.background.unwrap_or(palette.bg)));
        }

        fn update_buttons(&self) {
            let widgets = self.widgets();
            let state = self.imp().state.borrow();

            for (button, label, spinner, button_state) in [
                (
                    &widgets.main_button,
                    &widgets.main_label,
                    &widgets.main_spinner,
                    &state.main,
                ),
                (
                    &widgets.secondary_button,
                    &widgets.secondary_label,
                    &widgets.secondary_spinner,
                    &state.secondary,
                ),
            ] {
                button.set_visible(button_state.is_shown());
                button.set_sensitive(button_state.is_clickable());
                label.set_label(button_state.text.trim());
                spinner.set_visible(button_state.progress);
                spinner.set_spinning(button_state.progress);
            }

            // Layout: the secondary button sits left/right/above/below the main button.
            let bar = &widgets.bottom_bar;
            bar.set_visible(state.main.is_shown() || state.secondary.is_shown());
            bar.set_orientation(match state.secondary.position {
                ButtonPosition::Left | ButtonPosition::Right => gtk::Orientation::Horizontal,
                ButtonPosition::Top | ButtonPosition::Bottom => gtk::Orientation::Vertical,
            });

            bar.remove(&widgets.main_button);
            bar.remove(&widgets.secondary_button);
            match state.secondary.position {
                ButtonPosition::Left | ButtonPosition::Top => {
                    bar.append(&widgets.secondary_button);
                    bar.append(&widgets.main_button);
                }
                ButtonPosition::Right | ButtonPosition::Bottom => {
                    bar.append(&widgets.main_button);
                    bar.append(&widgets.secondary_button);
                }
            }
        }

        fn update_menu(&self) {
            let state = self.imp().state.borrow();
            let menu = &self.widgets().menu;

            menu.remove_all();
            menu.append(Some(&gettext("Reload Page")), Some("webapp.reload"));
            if state.settings_visible {
                menu.append(Some(&gettext("Settings")), Some("webapp.settings"));
            }
            if let Some(bot) = &state.attachment_bot {
                let label = if bot.is_added {
                    gettext("Remove from Attachment Menu")
                } else {
                    gettext("Add to Attachment Menu")
                };
                menu.append(Some(&label), Some("webapp.toggle-attachment"));
            }
            menu.append(Some(&gettext("Close")), Some("webapp.close"));
        }

        // ─── Popups ──────────────────────────────────────────────────────────────────────

        fn open_popup(&self, data: &Value) {
            let Some(params) = bridge::parse_popup(data) else {
                log::debug!("Invalid web_app_open_popup parameters");
                return;
            };

            {
                let mut state = self.imp().state.borrow_mut();
                if state.popup_open {
                    return;
                }
                state.popup_open = true;
            }

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let heading = if params.title.trim().is_empty() {
                        obj.bot_name().to_owned()
                    } else {
                        params.title.clone()
                    };

                    let dialog = adw::AlertDialog::builder()
                        .heading(heading)
                        .body(params.message.clone())
                        .build();

                    for (i, button) in params.buttons.iter().enumerate() {
                        let id = format!("btn:{i}");
                        let label = match button.kind {
                            PopupButtonKind::Ok => gettext("_OK"),
                            PopupButtonKind::Close => gettext("_Close"),
                            PopupButtonKind::Cancel => gettext("_Cancel"),
                            PopupButtonKind::Default | PopupButtonKind::Destructive => {
                                bridge::escape_mnemonic(&button.text)
                            }
                        };
                        dialog.add_response(&id, &label);
                        match button.kind {
                            PopupButtonKind::Default => dialog
                                .set_response_appearance(&id, adw::ResponseAppearance::Suggested),
                            PopupButtonKind::Destructive => dialog
                                .set_response_appearance(&id, adw::ResponseAppearance::Destructive),
                            _ => {}
                        }
                    }
                    dialog.set_default_response(Some("btn:0"));
                    // Escape / click outside: closes without a button id.
                    dialog.set_close_response("close");

                    let response = dialog.choose_future(Some(&obj)).await;
                    obj.imp().state.borrow_mut().popup_open = false;

                    let button = response
                        .strip_prefix("btn:")
                        .and_then(|i| i.parse::<usize>().ok())
                        .and_then(|i| params.buttons.get(i));
                    let payload = match button {
                        Some(button) => json!({ "button_id": button.id }),
                        None => json!({}),
                    };
                    obj.post_event("popup_closed", payload);
                }
            ));
        }

        // ─── TDLib backed requests ───────────────────────────────────────────────────────

        fn handle_data_send(&self, message: &BridgeMessage) {
            let Some(button_text) = self.config().send_data_button.clone() else {
                log::debug!("web_app_data_send outside of a keyboard button Mini App");
                return;
            };
            let Some(data) = message.str("data") else {
                return;
            };
            if data.is_empty() || data.len() > 4096 {
                return;
            }

            let data = data.to_owned();
            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    match tdlib::functions::send_web_app_data(bot_user_id, button_text, data, client_id)
                        .await
                    {
                        Ok(()) => obj.force_close(),
                        Err(e) => obj.toast(&e.message),
                    }
                }
            ));
        }

        fn invoke_custom_method(&self, data: &Value) {
            let Some(req_id) = data.get("req_id").cloned() else {
                return;
            };
            let Some(method) = data.get("method").and_then(Value::as_str).map(str::to_owned) else {
                self.post_event(
                    "custom_method_invoked",
                    json!({ "req_id": req_id, "error": "Method is missing." }),
                );
                return;
            };
            let params = data
                .get("params")
                .cloned()
                .unwrap_or_else(|| Value::Object(Default::default()))
                .to_string();

            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let payload = match tdlib::functions::send_web_app_custom_request(
                        bot_user_id,
                        method,
                        params,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::CustomRequestResult::CustomRequestResult(result)) => {
                            match serde_json::from_str::<Value>(&result.result) {
                                Ok(value) => json!({ "req_id": req_id, "result": value }),
                                Err(_) => json!({
                                    "req_id": req_id,
                                    "error": "Could not parse response.",
                                }),
                            }
                        }
                        Err(e) => json!({ "req_id": req_id, "error": e.message }),
                    };
                    obj.post_event("custom_method_invoked", payload);
                }
            ));
        }

        fn request_write_access(&self) {
            if std::mem::replace(&mut self.imp().state.borrow_mut().write_access_pending, true) {
                self.post_event("write_access_requested", json!({ "status": "cancelled" }));
                return;
            }

            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let allowed = obj
                        .confirm(
                            &gettext("Allow Messages?"),
                            &gettext_f(
                                "Allow {bot} to send you messages?",
                                &[("bot", obj.bot_name())],
                            ),
                            &gettext("_Allow"),
                            false,
                        )
                        .await
                        && match tdlib::functions::allow_bot_to_send_messages(bot_user_id, client_id)
                            .await
                        {
                            Ok(()) => true,
                            Err(e) => {
                                obj.toast(&e.message);
                                false
                            }
                        };

                    obj.imp().state.borrow_mut().write_access_pending = false;
                    obj.post_event(
                        "write_access_requested",
                        json!({ "status": if allowed { "allowed" } else { "cancelled" } }),
                    );
                }
            ));
        }

        fn request_phone(&self) {
            if std::mem::replace(&mut self.imp().state.borrow_mut().phone_pending, true) {
                self.post_event("phone_requested", json!({ "status": "cancelled" }));
                return;
            }

            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let shared = obj
                        .confirm(
                            &gettext("Share Phone Number?"),
                            &gettext_f(
                                "{bot} will receive your phone number.",
                                &[("bot", obj.bot_name())],
                            ),
                            &gettext("_Share"),
                            false,
                        )
                        .await
                        && match tdlib::functions::share_phone_number(bot_user_id, client_id).await
                        {
                            Ok(()) => true,
                            Err(e) => {
                                obj.toast(&e.message);
                                false
                            }
                        };

                    obj.imp().state.borrow_mut().phone_pending = false;
                    obj.post_event(
                        "phone_requested",
                        json!({ "status": if shared { "sent" } else { "cancelled" } }),
                    );
                }
            ));
        }

        fn read_clipboard(&self, data: &Value) {
            let Some(req_id) = data.get("req_id").cloned() else {
                return;
            };

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    // The page may only read the clipboard with the user's consent. Once
                    // granted, the consent lasts for the lifetime of this window.
                    let granted = obj.imp().state.borrow().clipboard_allowed;
                    let allowed = granted
                        || obj
                            .confirm(
                                &gettext("Read Clipboard?"),
                                &gettext_f(
                                    "Allow {bot} to read text from your clipboard?",
                                    &[("bot", obj.bot_name())],
                                ),
                                &gettext("_Allow"),
                                false,
                            )
                            .await;

                    let text = if allowed {
                        obj.imp().state.borrow_mut().clipboard_allowed = true;
                        match obj.clipboard().read_text_future().await {
                            Ok(text) => text.map(|t| t.to_string()),
                            Err(e) => {
                                log::debug!("Could not read the clipboard: {e}");
                                None
                            }
                        }
                    } else {
                        None
                    };

                    obj.post_event(
                        "clipboard_text_received",
                        json!({ "req_id": req_id, "data": text }),
                    );
                }
            ));
        }

        fn request_file_download(&self, message: &BridgeMessage) {
            let url = message.str("url").unwrap_or_default().to_owned();
            let file_name = bridge::sanitize_file_name(message.str("file_name").unwrap_or_default());

            if !bridge::is_http_url(&url) || message.str("file_name").unwrap_or_default().is_empty()
            {
                self.post_event("file_download_requested", json!({ "status": "cancelled" }));
                return;
            }

            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    // Let TDLib vet the file (size limits, bot permissions) first.
                    if let Err(e) = tdlib::functions::check_web_app_file_download(
                        bot_user_id,
                        file_name.clone(),
                        url.clone(),
                        client_id,
                    )
                    .await
                    {
                        obj.toast(&e.message);
                        obj.post_event("file_download_requested", json!({ "status": "cancelled" }));
                        return;
                    }

                    let confirmed = obj
                        .confirm(
                            &gettext("Download File?"),
                            &gettext_f(
                                "{bot} wants to download “{file}”.",
                                &[("bot", obj.bot_name()), ("file", &file_name)],
                            ),
                            &gettext("_Download"),
                            false,
                        )
                        .await;

                    if !confirmed || !obj.start_download(&url, &file_name) {
                        obj.post_event("file_download_requested", json!({ "status": "cancelled" }));
                        return;
                    }

                    obj.post_event("file_download_requested", json!({ "status": "downloading" }));
                }
            ));
        }

        /// Starts a download into the user's Downloads folder. Returns `false` if it could
        /// not be started.
        fn start_download(&self, url: &str, file_name: &str) -> bool {
            let Some(session) = self.widgets().webview.network_session() else {
                return false;
            };
            let Some(download) = session.download_uri(url) else {
                return false;
            };

            let directory = glib::user_special_dir(glib::UserDirectory::Downloads)
                .unwrap_or_else(glib::home_dir);
            if let Err(e) = std::fs::create_dir_all(&directory) {
                log::warn!("Could not create {directory:?}: {e}");
            }
            let destination = bridge::unique_file_path(&directory, file_name);
            let shown_name = destination
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| file_name.to_owned());

            download.connect_decide_destination(clone!(
                #[strong]
                destination,
                move |download, _suggested| {
                    download.set_allow_overwrite(false);
                    match destination.to_str() {
                        Some(path) => {
                            download.set_destination(path);
                            true
                        }
                        None => false,
                    }
                }
            ));
            download.connect_finished(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.toast(&gettext_f("Downloaded “{file}”", &[("file", &shown_name)]))
            ));
            download.connect_failed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, error| {
                    log::warn!("Mini App download failed: {error}");
                    obj.toast(&gettext("Download failed"));
                }
            ));

            true
        }

        // ─── Attachment menu bot ─────────────────────────────────────────────────────────

        fn fetch_attachment_bot(&self) {
            let request = &self.config().request;
            let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    // Fails with an error for bots that are not attachment menu bots.
                    if let Ok(tdlib::enums::AttachmentMenuBot::AttachmentMenuBot(bot)) =
                        tdlib::functions::get_attachment_menu_bot(bot_user_id, client_id).await
                    {
                        obj.imp().state.borrow_mut().attachment_bot = Some(bot);
                        obj.update_menu();
                    }
                }
            ));
        }

        fn toggle_attachment_bot(&self) {
            let Some(bot) = self.imp().state.borrow().attachment_bot.clone() else {
                return;
            };
            let client_id = self.config().request.client_id;

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let add = !bot.is_added;
                    let confirmed = if add {
                        obj.confirm(
                            &gettext("Add to Attachment Menu?"),
                            &gettext_f(
                                "{bot} will be added to the attachment menu of your chats.",
                                &[("bot", obj.bot_name())],
                            ),
                            &gettext("_Add"),
                            false,
                        )
                        .await
                    } else {
                        obj.confirm(
                            &gettext("Remove from Attachment Menu?"),
                            &gettext_f(
                                "{bot} will be removed from the attachment menu.",
                                &[("bot", obj.bot_name())],
                            ),
                            &gettext("_Remove"),
                            true,
                        )
                        .await
                    };
                    if !confirmed {
                        return;
                    }

                    // Adding with write access when the bot asks for it (the user confirmed
                    // the dialog above).
                    let allow_write_access = add && bot.request_write_access;
                    match tdlib::functions::toggle_bot_is_added_to_attachment_menu(
                        bot.bot_user_id,
                        add,
                        allow_write_access,
                        client_id,
                    )
                    .await
                    {
                        Ok(()) => {
                            if let Some(bot) = obj.imp().state.borrow_mut().attachment_bot.as_mut() {
                                bot.is_added = add;
                            }
                            obj.update_menu();
                        }
                        Err(e) => obj.toast(&e.message),
                    }
                }
            ));
        }
    }
}
