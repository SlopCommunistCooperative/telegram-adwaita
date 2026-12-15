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

use std::path::PathBuf;
use std::rc::Rc;

use gtk::gio;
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
#[cfg(all(feature = "webapps", feature = "showcase"))]
pub(crate) use self::webkit_impl::create_showcase_window;

/// Hook called when a Mini App requests opening a Telegram link.
pub(crate) type OpenTelegramLinkHook = Rc<dyn Fn(&str)>;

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
    pub(crate) open_telegram_link: Option<OpenTelegramLinkHook>,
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


/// Resolved Mini App launch metadata returned by [`MiniAppHost::resolve`].
#[derive(Debug, Clone)]
pub(super) struct ResolvedWebApp {
    pub(super) url: String,
    pub(super) launch_id: Option<i64>,
    pub(super) send_data_button: Option<String>,
    pub(super) mode: tdlib::enums::WebAppOpenMode,
}

/// Queued Mini App Device/Secure storage operation.
pub(super) struct StorageTask {
    pub(super) kind: crate::services::web_app_storage::StorageKind,
    pub(super) op: crate::ui::session::content::web_app_bridge::StorageOp,
    pub(super) data: serde_json::Value,
}

/// Marker file recording that the user accepted the third-party Mini App warning for a bot.
const ACCEPTED_FILE: &str = "accepted";

/// Host boundary encapsulating TDLib Mini App domain RPCs and per-bot isolated
/// storage, keeping WebKitGTK window chrome decoupled from `ClientStateSession`
/// and `WebAppStorage` details.
#[derive(Clone)]
pub(super) struct MiniAppHost {
    client_id: i32,
    session_key: String,
    bot_user_id: i64,
    chat_id: i64,
    storage: crate::services::web_app_storage::WebAppStorage,
}

impl MiniAppHost {
    pub(super) fn from_request(request: &WebAppRequest) -> Self {
        Self {
            client_id: request.client_id,
            session_key: request.session_key.clone(),
            bot_user_id: request.bot_user_id,
            chat_id: request.chat_id,
            storage: crate::services::web_app_storage::WebAppStorage::for_bot(
                &request.session_key,
                request.bot_user_id,
            ),
        }
    }

    pub(super) fn bot_data_dir(&self) -> PathBuf {
        let key = crate::services::web_app_storage::sanitize_path_component(&self.session_key);
        crate::utils::data_dir()
            .join("webapps")
            .join(key)
            .join(format!("bot-{}", self.bot_user_id))
    }

    pub(super) fn network_session_dirs(&self) -> (String, PathBuf, PathBuf) {
        let key = crate::services::web_app_storage::sanitize_path_component(&self.session_key);
        let map_key = format!("{key}:{}", self.bot_user_id);
        let base = self.bot_data_dir();
        (map_key, base.join("web-data"), base.join("web-cache"))
    }

    pub(super) async fn ensure_web_dirs(&self) {
        let base = self.bot_data_dir();
        let _ = gio::spawn_blocking(move || {
            for sub in ["web-data", "web-cache"] {
                let dir = base.join(sub);
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    log::warn!("Could not create {dir:?}: {e}");
                }
            }
        })
        .await;
    }

    pub(super) async fn has_accepted_bot(&self) -> bool {
        let marker = self.bot_data_dir().join(ACCEPTED_FILE);
        gio::spawn_blocking(move || marker.exists())
            .await
            .unwrap_or(false)
    }

    pub(super) async fn mark_bot_accepted(&self) {
        let dir = self.bot_data_dir();
        let marker = dir.join(ACCEPTED_FILE);
        let bot_user_id = self.bot_user_id;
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
                log::warn!(
                    "Could not spawn Mini App consent write task for bot {bot_user_id}: {e:?}"
                );
            }
        }
    }

    pub(super) async fn resolve(
        &self,
        source: LaunchSource,
        parameters: tdlib::types::WebAppOpenParameters,
    ) -> Result<ResolvedWebApp, String> {
        use crate::model::ClientStateSession;
        use tdlib::enums::WebAppOpenMode;

        match source {
            LaunchSource::Chat {
                url,
                topic_id,
                reply_to,
            } => {
                let info = ClientStateSession::open_web_app_for_client(
                    self.client_id,
                    self.chat_id,
                    self.bot_user_id,
                    url,
                    topic_id,
                    reply_to,
                    parameters,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(ResolvedWebApp {
                    url: info.url,
                    launch_id: Some(info.launch_id),
                    send_data_button: None,
                    mode: WebAppOpenMode::FullSize,
                })
            }
            LaunchSource::Main { start_parameter } => {
                let app = ClientStateSession::get_main_web_app_for_client(
                    self.client_id,
                    self.chat_id,
                    self.bot_user_id,
                    start_parameter,
                    parameters,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(ResolvedWebApp {
                    url: app.url,
                    launch_id: None,
                    send_data_button: None,
                    mode: app.mode,
                })
            }
            LaunchSource::Simple { url, button_text } => {
                let resolved_url = ClientStateSession::get_web_app_url_for_client(
                    self.client_id,
                    self.bot_user_id,
                    url,
                    parameters,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(ResolvedWebApp {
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
                let resolved_url = ClientStateSession::get_web_app_link_url_for_client(
                    self.client_id,
                    self.chat_id,
                    self.bot_user_id,
                    short_name,
                    start_parameter,
                    allow_write_access,
                    parameters,
                )
                .await
                .map_err(|e| e.message)?;

                Ok(ResolvedWebApp {
                    url: resolved_url,
                    launch_id: None,
                    send_data_button: None,
                    mode: WebAppOpenMode::FullSize,
                })
            }
        }
    }

    pub(super) async fn run_storage_task(
        &self,
        task: StorageTask,
    ) -> Result<Option<(&'static str, serde_json::Value)>, String> {
        let storage = self.storage.clone();
        gio::spawn_blocking(move || {
            crate::ui::session::content::web_app_bridge::handle_storage_event(
                &storage, task.kind, task.op, &task.data,
            )
        })
        .await
        .map_err(|_| "Mini App storage worker panicked".to_string())
    }

    pub(super) async fn close_web_app(&self, launch_id: i64) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::close_web_app_for_client(self.client_id, launch_id).await
    }

    pub(super) async fn send_web_app_data(
        &self,
        button_text: String,
        data: String,
    ) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::send_web_app_data_for_client(
            self.client_id,
            self.bot_user_id,
            button_text,
            data,
        )
        .await
    }

    pub(super) async fn invoke_custom_method(
        &self,
        method: String,
        parameters: String,
    ) -> Result<String, tdlib::types::Error> {
        crate::model::ClientStateSession::send_web_app_custom_request_for_client(
            self.client_id,
            self.bot_user_id,
            method,
            parameters,
        )
        .await
    }

    pub(super) async fn allow_bot_to_send_messages(&self) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::allow_bot_to_send_messages_for_client(
            self.client_id,
            self.bot_user_id,
        )
        .await
    }

    pub(super) async fn share_phone_number(&self) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::share_phone_number_for_client(
            self.client_id,
            self.bot_user_id,
        )
        .await
    }

    pub(super) async fn check_file_download(
        &self,
        file_name: String,
        url: String,
    ) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::check_web_app_file_download_for_client(
            self.client_id,
            self.bot_user_id,
            file_name,
            url,
        )
        .await
    }

    pub(super) async fn get_attachment_menu_bot(
        &self,
    ) -> Result<tdlib::types::AttachmentMenuBot, tdlib::types::Error> {
        crate::model::ClientStateSession::get_attachment_menu_bot_for_client(
            self.client_id,
            self.bot_user_id,
        )
        .await
    }

    pub(super) async fn toggle_attachment_menu_bot(
        &self,
        is_added: bool,
        allow_write_access: bool,
    ) -> Result<(), tdlib::types::Error> {
        crate::model::ClientStateSession::toggle_bot_is_added_to_attachment_menu_for_client(
            self.client_id,
            self.bot_user_id,
            is_added,
            allow_write_access,
        )
        .await
    }
}

#[cfg(feature = "webapps")]
mod webkit_impl;
