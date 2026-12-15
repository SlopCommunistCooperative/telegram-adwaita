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

use super::current_palette;
use super::open_uri_externally;
use super::rgba;
use super::WebAppWindow;
use crate::i18n::gettext_f;
use crate::ui::session::content::web_app_bridge as bridge;
use crate::ui::session::content::web_app_bridge::BridgeMessage;
use crate::ui::session::content::web_app_bridge::ButtonPosition;
use crate::ui::session::content::web_app_bridge::ButtonState;
use crate::ui::session::content::web_app_bridge::ColorSpec;
use crate::ui::session::content::web_app_bridge::NavigationDecision;
use crate::ui::session::content::web_app_bridge::PopupButtonKind;
use crate::ui::session::content::web_app_bridge::WindowColors;
use crate::utils;

impl WebAppWindow {
    // ─── Rust → JS ───────────────────────────────────────────────────────────────────

    pub(super) fn post_event(&self, event_type: &str, data: Value) {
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

    pub(super) fn post_theme(&self) {
        self.post_event(
            "theme_changed",
            current_palette().theme_changed_payload(),
        );
    }

    pub(super) fn post_viewport(&self, stable: bool) {
        let webview = &self.widgets().webview;
        self.post_event(
            "viewport_changed",
            bridge::viewport_payload(webview.width() as f64, webview.height() as f64, stable),
        );
    }

    pub(super) fn post_safe_areas(&self) {
        self.post_event("safe_area_changed", bridge::zero_insets_payload());
        self.post_event("content_safe_area_changed", bridge::zero_insets_payload());
    }

    pub(super) fn toast(&self, title: &str) {
        self.widgets().toast_overlay.add_toast(
            adw::Toast::builder()
                .title(title)
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }

    // ─── Event handlers ──────────────────────────────────────────────────────────────

    pub(super) fn on_load_finished(&self) {
        let widgets = self.widgets();
        widgets.loading.set_spinning(false);
        widgets.loading.set_visible(false);

        self.post_viewport(true);
        self.post_safe_areas();
        self.post_theme();
    }

    pub(super) fn on_resized(&self) {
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

    pub(super) fn on_theme_changed(&self) {
        self.post_theme();
        self.apply_colors();
    }

    pub(super) fn on_decide_policy(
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

    pub(super) fn route_navigation(&self, uri: &str, new_window: bool) {
        self.apply_navigation(bridge::classify_navigation(uri, new_window));
    }

    pub(super) fn apply_navigation(&self, decision: NavigationDecision) {
        match decision {
            NavigationDecision::Allow | NavigationDecision::Block => {}
            NavigationDecision::OpenTelegram(url) => self.open_telegram_link(&url),
            NavigationDecision::OpenExternal(url) => open_uri_externally(self, &url),
        }
    }

    pub(super) fn open_telegram_link(&self, url: &str) {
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

    pub(super) fn on_permission_request(&self, request: &webkit6::PermissionRequest) {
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
    pub(super) async fn confirm(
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

    pub(super) fn handle_raw_message(&self, raw: &str) {
        match bridge::parse_bridge_message(raw) {
            Some(message) => self.handle_event(message),
            None => log::debug!("Ignoring malformed Mini App message"),
        }
    }

    pub(super) fn handle_event(&self, message: BridgeMessage) {
        let event = message.event_type.as_str();
        let data = &message.data;
        log::trace!("Mini App event {event}");

        if let Some((kind, op)) = bridge::storage_event_kind(event) {
            if data.get("req_id").is_none() {
                return;
            }
            self.enqueue_storage_task(super::StorageTask {
                kind,
                op,
                data: data.clone(),
            });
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

    fn enqueue_storage_task(&self, task: super::StorageTask) {
        let sender = {
            let mut state = self.imp().state.borrow_mut();
            if state.closed {
                return;
            }
            if let Some(sender) = &state.storage_sender {
                sender.clone()
            } else {
                let (sender, receiver) = async_channel::unbounded::<super::StorageTask>();
                state.storage_sender = Some(sender.clone());
                let host = self.host().clone();
                let window = self.downgrade();
                let webview = self.widgets().webview.downgrade();
                utils::spawn(async move {
                    while let Ok(task) = receiver.recv().await {
                        let result = host.run_storage_task(task).await;
                        let Some(window) = window.upgrade() else {
                            break;
                        };
                        if webview.upgrade().is_none() {
                            break;
                        }
                        match result {
                            Ok(Some((answer, payload))) => {
                                window.post_event(answer, payload);
                            }
                            Ok(None) => {}
                            Err(e) => {
                                log::warn!("Mini App storage task failed: {e:?}");
                            }
                        }
                    }
                });
                sender
            }
        };
        let _ = sender.try_send(task);
    }

    pub(super) fn force_close(&self) {
        self.imp().state.borrow_mut().force_close = true;
        self.close();
    }

    pub(super) fn open_link(&self, url: &str) {
        if bridge::is_telegram_link(url) {
            self.open_telegram_link(url);
        } else if bridge::is_http_url(url) {
            open_uri_externally(self, url);
        } else {
            log::warn!("Refusing to open non-http(s) Mini App link");
        }
    }

    // ─── Closing ─────────────────────────────────────────────────────────────────────

    pub(super) fn needs_close_confirmation(&self) -> bool {
        let state = self.imp().state.borrow();
        state.close_confirmation && !state.force_close && !state.closed
    }

    pub(super) fn confirm_close(&self) {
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
    pub(super) fn finalize_close(&self) {
        let (launch_id, handlers, surface_handler) = {
            let mut state = self.imp().state.borrow_mut();
            if state.closed {
                return;
            }
            state.closed = true;
            state.storage_sender.take();
            (
                state.launch_id.take(),
                std::mem::take(&mut state.style_handlers),
                state.surface_layout_handler.take(),
            )
        };

        if let Some((surface_weak, handler_id)) = surface_handler {
            if let Some(surface) = surface_weak.upgrade() {
                surface.disconnect(handler_id);
            }
        }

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
            if let Some(config) = self.imp().config.get() {
                let host = config.host.clone();
                utils::spawn(async move {
                    if let Err(e) = host.close_web_app(launch_id).await {
                        log::warn!("closeWebApp failed: {}", e.message);
                    }
                });
            }
        }
    }

    // ─── Colors & bottom bar ─────────────────────────────────────────────────────────

    pub(super) fn apply_colors(&self) {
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

    pub(super) fn update_buttons(&self) {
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

    pub(super) fn update_menu(&self) {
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

    pub(super) fn open_popup(&self, data: &Value) {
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

}
