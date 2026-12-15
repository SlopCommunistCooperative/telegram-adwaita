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


#[cfg(feature = "webapps")]
mod webkit_impl;
