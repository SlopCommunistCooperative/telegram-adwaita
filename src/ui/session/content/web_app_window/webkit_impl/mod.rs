use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use serde_json::json;
use webkit6::prelude::*;

use super::LaunchSource;
use super::WebAppRequest;
use crate::i18n::gettext_f;
use crate::ui::session::content::web_app_bridge as bridge;
use crate::ui::session::content::web_app_bridge::ButtonState;
use crate::ui::session::content::web_app_bridge::ColorSpec;
use crate::ui::session::content::web_app_bridge::Rgb;
use crate::ui::session::content::web_app_bridge::ThemePalette;
use crate::utils;
use crate::services::web_app_storage::WebAppStorage;


mod bridge_dispatch;
mod tdlib_actions;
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
            let info = crate::model::ClientStateSession::open_web_app_for_client(
                client_id,
                request.chat_id,
                request.bot_user_id,
                url,
                topic_id,
                reply_to,
                params,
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
            let app = crate::model::ClientStateSession::get_main_web_app_for_client(
                client_id,
                request.chat_id,
                request.bot_user_id,
                start_parameter,
                params,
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
            let resolved_url = crate::model::ClientStateSession::get_web_app_url_for_client(
                client_id,
                request.bot_user_id,
                url,
                params,
            )
            .await
            .map_err(|e| e.message)?;

            Ok(Resolved {
                url: resolved_url,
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
            let resolved_url =
                crate::model::ClientStateSession::get_web_app_link_url_for_client(
                    client_id,
                    request.chat_id,
                    request.bot_user_id,
                    short_name,
                    start_parameter,
                    allow_write_access,
                    params,
                )
                .await
                .map_err(|e| e.message)?;

            Ok(Resolved {
                url: resolved_url,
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
    let key = crate::services::web_app_storage::sanitize_path_component(session_key);
    utils::data_dir()
        .join("webapps")
        .join(key)
        .join(format!("bot-{bot_user_id}"))
}

async fn has_accepted_bot(marker: std::path::PathBuf) -> bool {
    gio::spawn_blocking(move || marker.exists())
        .await
        .unwrap_or(false)
}

async fn accept_bot(parent: Option<&gtk::Widget>, request: &WebAppRequest) -> bool {
    let dir = bot_data_dir(&request.session_key, request.bot_user_id);
    let marker = dir.join(ACCEPTED_FILE);
    if has_accepted_bot(marker.clone()).await {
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
    let bot_user_id = request.bot_user_id;
    match gio::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&marker, b""))
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            log::warn!("Could not record Mini App consent for bot {bot_user_id}: {e}");
        }
        Err(e) => {
            log::warn!("Could not spawn Mini App consent write task for bot {bot_user_id}: {e:?}");
        }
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

        match result {
            Ok(resolved) => {
                let base = bot_data_dir(&request.session_key, request.bot_user_id);
                let _ = gio::spawn_blocking(move || {
                    for sub in ["web-data", "web-cache"] {
                        let dir = base.join(sub);
                        if let Err(e) = std::fs::create_dir_all(&dir) {
                            log::warn!("Could not create {dir:?}: {e}");
                        }
                    }
                })
                .await;

                let parent = parent.upgrade();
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
                if let Some(parent) = parent.upgrade() {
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
        crate::services::web_app_storage::sanitize_path_component(session_key),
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

pub(super) struct StorageTask {
    pub(super) kind: crate::services::web_app_storage::StorageKind,
    pub(super) op: bridge::StorageOp,
    pub(super) data: serde_json::Value,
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
    storage_sender: Option<async_channel::Sender<StorageTask>>,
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

}
