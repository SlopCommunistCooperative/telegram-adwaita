use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use serde_json::json;
use serde_json::Value;
use webkit6::prelude::*;

use super::WebAppWindow;
use crate::i18n::gettext_f;
use crate::model::ClientStateSession;
use crate::ui::session::content::web_app_bridge as bridge;
use crate::ui::session::content::web_app_bridge::BridgeMessage;
use crate::utils;

impl WebAppWindow {
    // ─── TDLib backed requests ───────────────────────────────────────────────────────

    pub(super) fn handle_data_send(&self, message: &BridgeMessage) {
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
                match ClientStateSession::send_web_app_data_for_client(
                    client_id,
                    bot_user_id,
                    button_text,
                    data,
                )
                .await
                {
                    Ok(()) => obj.force_close(),
                    Err(e) => obj.toast(&e.message),
                }
            }
        ));
    }

    pub(super) fn invoke_custom_method(&self, data: &Value) {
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
                let payload = match ClientStateSession::send_web_app_custom_request_for_client(
                    client_id,
                    bot_user_id,
                    method,
                    params,
                )
                .await
                {
                    Ok(result) => match serde_json::from_str::<Value>(&result) {
                        Ok(value) => json!({ "req_id": req_id, "result": value }),
                        Err(_) => json!({
                            "req_id": req_id,
                            "error": "Could not parse response.",
                        }),
                    },
                    Err(e) => json!({ "req_id": req_id, "error": e.message }),
                };
                obj.post_event("custom_method_invoked", payload);
            }
        ));
    }

    pub(super) fn request_write_access(&self) {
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
                    && match ClientStateSession::allow_bot_to_send_messages_for_client(
                        client_id,
                        bot_user_id,
                    )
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

    pub(super) fn request_phone(&self) {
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
                    && match ClientStateSession::share_phone_number_for_client(
                        client_id,
                        bot_user_id,
                    )
                    .await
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

    pub(super) fn read_clipboard(&self, data: &Value) {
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

    pub(super) fn request_file_download(&self, message: &BridgeMessage) {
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
                if let Err(e) = ClientStateSession::check_web_app_file_download_for_client(
                    client_id,
                    bot_user_id,
                    file_name.clone(),
                    url.clone(),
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
    pub(super) fn start_download(&self, url: &str, file_name: &str) -> bool {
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

    pub(super) fn fetch_attachment_bot(&self) {
        let request = &self.config().request;
        let (bot_user_id, client_id) = (request.bot_user_id, request.client_id);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                // Fails with an error for bots that are not attachment menu bots.
                if let Ok(bot) =
                    ClientStateSession::get_attachment_menu_bot_for_client(client_id, bot_user_id)
                        .await
                {
                    obj.imp().state.borrow_mut().attachment_bot = Some(bot);
                    obj.update_menu();
                }
            }
        ));
    }

    pub(super) fn toggle_attachment_bot(&self) {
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
                match ClientStateSession::toggle_bot_is_added_to_attachment_menu_for_client(
                    client_id,
                    bot.bot_user_id,
                    add,
                    allow_write_access,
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
