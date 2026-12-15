//! UI-side navigation coordinator executing pure [`NavigationIntent`] outcomes
//! produced by [`crate::services::link_handler::LinkResolver`].

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::services::link_handler::{
    self, LinkContext, LinkResolver, NavigationIntent, WebAppRequest,
};
use crate::types::ChatId;
use crate::ui;
use crate::utils;

/// How long to wait for a selected chat's history to be shown before jumping in it.
const HISTORY_WAIT_TICKS: u32 = 30;
const HISTORY_WAIT_TICK: Duration = Duration::from_millis(100);
/// Time for a freshly shown history to load its first page before a jump.
const HISTORY_SETTLE_DELAY: Duration = Duration::from_millis(300);

fn app_windows() -> Vec<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .collect()
}

fn find_descendant<T: IsA<gtk::Widget>>(
    root: &gtk::Widget,
    pred: &dyn Fn(&T) -> bool,
) -> Option<T> {
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(t) = c.downcast_ref::<T>() {
            if pred(t) {
                return Some(t.clone());
            }
        }
        if let Some(found) = find_descendant::<T>(&c, pred) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// Opens a non-Telegram URL in the desktop's default application. Never panics and
/// silently ignores a dismissed / cancelled launch.
pub(crate) fn open_external_url(parent: Option<&gtk::Window>, url: &str) {
    let Some(url) = link_handler::sanitize_external_url(url) else {
        log::warn!("Refusing to open URL with unsupported scheme or empty value");
        return;
    };

    let launched = url.clone();
    gtk::UriLauncher::new(&url).launch(parent, gio::Cancellable::NONE, move |res| {
        if let Err(err) = res {
            if err.matches(gtk::DialogError::Dismissed) || err.matches(gio::IOErrorEnum::Cancelled)
            {
                return;
            }
            log::warn!("UriLauncher failed for {launched}: {err}");
        }
    });
}

/// Opens `url`: Telegram links are routed in-app, everything else goes to the browser.
pub(crate) fn open_url(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    url: String,
) {
    let coordinator = NavigationCoordinator::new(widget.upcast_ref(), session);
    utils::spawn(async move {
        coordinator.open_url(url).await;
    });
}

/// Routes an already resolved `InternalLinkType`. `original_url` is the link it came from
/// (used as an external fallback for link types that are not supported natively).
#[allow(dead_code)]
pub(crate) fn dispatch_internal_link_type(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    link: tdlib::enums::InternalLinkType,
    original_url: &str,
) {
    let coordinator = NavigationCoordinator::new(widget.upcast_ref(), session);
    let original_url = original_url.to_owned();
    utils::spawn(async move {
        coordinator
            .dispatch_internal_link_type(link, &original_url)
            .await;
    });
}

/// Launches a Mini App triggered from a bot inline, reply-keyboard, or menu button.
pub(crate) fn launch_bot_web_app(
    widget: &impl IsA<gtk::Widget>,
    req: ui::bot_hooks::BotWebAppRequest,
) {
    let Some(session) = req.chat.session() else {
        log::warn!("Cannot launch Mini App: chat session is no longer active");
        return;
    };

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

    let Some(web_req) = make_web_app_request(
        widget.upcast_ref(),
        &session,
        req.bot_user_id,
        bot_name,
        req.chat.id(),
    ) else {
        return;
    };

    match req.source {
        ui::bot_hooks::BotWebAppSource::KeyboardButton => {
            ui::web_app_window::launch_simple_web_app(widget, web_req, req.url, req.button_text);
        }
        ui::bot_hooks::BotWebAppSource::InlineButton { .. }
        | ui::bot_hooks::BotWebAppSource::MenuButton => {
            ui::web_app_window::launch_chat_web_app(widget, web_req, req.url, None, None);
        }
    }
}

fn make_web_app_request(
    widget: &gtk::Widget,
    session: &model::ClientStateSession,
    bot_user_id: i64,
    bot_name: String,
    chat_id: i64,
) -> Option<ui::web_app_window::WebAppRequest> {
    let client = session.client()?;
    let client_id = session.client_id();
    if client_id == 0 {
        return None;
    }

    let session_key = client.database_info().0.directory_base_name.clone();
    let weak_widget = widget.downgrade();
    let weak_session = session.downgrade();

    Some(
        ui::web_app_window::WebAppRequest::new(client_id, session_key, bot_user_id, bot_name)
            .chat_id(chat_id)
            .on_open_telegram_link(move |url| {
                if let (Some(w), Some(s)) = (weak_widget.upgrade(), weak_session.upgrade()) {
                    open_url(&w, &s, url.to_owned());
                }
            }),
    )
}

/// GTK/Adwaita coordinator that resolves links via [`LinkResolver`] and applies
/// the resulting [`NavigationIntent`] on the active window/session.
#[derive(Clone)]
pub(crate) struct NavigationCoordinator {
    widget: glib::WeakRef<gtk::Widget>,
    session: model::ClientStateSession,
}

impl NavigationCoordinator {
    pub(crate) fn new(widget: &gtk::Widget, session: &model::ClientStateSession) -> Self {
        Self {
            widget: widget.downgrade(),
            session: session.clone(),
        }
    }

    pub(crate) async fn open_url(&self, url: String) {
        let ctx = LinkContext {
            active_chat_id: self.active_chat_id(),
        };
        let intent = LinkResolver::new(&self.session).resolve_url(url, ctx).await;
        self.execute(intent).await;
    }

    #[allow(dead_code)]
    pub(crate) async fn dispatch_internal_link_type(
        &self,
        link: tdlib::enums::InternalLinkType,
        original_url: &str,
    ) {
        let ctx = LinkContext {
            active_chat_id: self.active_chat_id(),
        };
        let intent = LinkResolver::new(&self.session)
            .resolve_internal_link(link, original_url, ctx)
            .await;
        self.execute(intent).await;
    }

    fn anchor(&self) -> Option<gtk::Widget> {
        if let Some(w) = self.widget.upgrade() {
            if w.root().is_some() {
                return Some(w);
            }
        }
        let windows = app_windows();
        windows
            .iter()
            .find(|w| w.is_active())
            .or_else(|| windows.first())
            .map(|w| w.clone().upcast())
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.anchor()
            .and_then(|w| w.root())
            .and_downcast::<gtk::Window>()
    }

    fn ui_session(&self) -> Option<ui::Session> {
        if let Some(w) = self.widget.upgrade() {
            if let Some(s) = w
                .downcast_ref::<ui::Session>()
                .cloned()
                .or_else(|| {
                    w.ancestor(ui::Session::static_type())
                        .and_downcast::<ui::Session>()
                })
            {
                return Some(s);
            }
        }
        for win in app_windows() {
            let found = find_descendant::<ui::Session>(win.upcast_ref(), &|s| {
                s.model().as_ref() == Some(&self.session)
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn find_history(&self, chat_id: Option<ChatId>) -> Option<ui::ChatHistory> {
        let pred = |h: &ui::ChatHistory| {
            h.is_mapped()
                && match (chat_id, h.chat()) {
                    (Some(id), Some(chat)) => chat.id() == id,
                    (None, Some(_)) => true,
                    _ => false,
                }
        };

        if let Some(w) = self.widget.upgrade() {
            if let Some(h) = w
                .ancestor(ui::ChatHistory::static_type())
                .and_downcast::<ui::ChatHistory>()
            {
                if pred(&h) {
                    return Some(h);
                }
            }
        }
        for win in app_windows() {
            if let Some(h) = find_descendant::<ui::ChatHistory>(win.upcast_ref(), &pred) {
                return Some(h);
            }
        }
        None
    }

    fn active_chat_id(&self) -> Option<ChatId> {
        self.find_history(None)
            .and_then(|h| h.chat())
            .map(|c| c.id())
    }

    fn toast(&self, message: &str) {
        let toast = adw::Toast::builder()
            .title(message)
            .timeout(3)
            .priority(adw::ToastPriority::High)
            .build();

        if let Some(w) = self.widget.upgrade() {
            if let Some(overlay) = w
                .ancestor(adw::ToastOverlay::static_type())
                .and_downcast::<adw::ToastOverlay>()
            {
                overlay.add_toast(toast);
                return;
            }
        }
        for win in app_windows() {
            if let Some(overlay) = find_descendant::<adw::ToastOverlay>(win.upcast_ref(), &|_| true)
            {
                overlay.add_toast(toast);
                return;
            }
        }
        log::info!("{message}");
    }

    fn open_external(&self, url: &str) {
        open_external_url(self.parent_window().as_ref(), url);
    }

    async fn confirm(&self, heading: &str, body: &str, confirm_label: &str) -> bool {
        let Some(anchor) = self.anchor() else {
            return false;
        };

        let alert = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .default_response("confirm")
            .close_response("cancel")
            .build();
        alert.add_response("cancel", &gettext("Cancel"));
        alert.add_response("confirm", confirm_label);
        alert.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);

        alert.choose_future(Some(&anchor)).await == "confirm"
    }

    fn select_chat(&self, client_id: i32, chat_id: ChatId) {
        if let Some(window) = self.parent_window().and_downcast::<ui::Window>() {
            window.select_chat(client_id, chat_id);
        } else if let Some(session) = self.ui_session() {
            session.select_chat(chat_id);
        }
    }

    fn show_profile(&self, chat: &model::Chat) {
        ui::ChatInfoWindow::new(&self.parent_window(), chat).present();
    }

    async fn jump_to_message(&self, chat_id: ChatId, message_id: i64) {
        if message_id <= 0 {
            return;
        }
        for _ in 0..HISTORY_WAIT_TICKS {
            if let Some(history) = self.find_history(Some(chat_id)) {
                glib::timeout_future(HISTORY_SETTLE_DELAY).await;
                if history.chat().is_some_and(|chat| chat.id() == chat_id) {
                    history.jump_to_message(message_id);
                }
                return;
            }
            glib::timeout_future(HISTORY_WAIT_TICK).await;
        }
        log::warn!("Chat {chat_id} was not shown; cannot jump to message {message_id}");
    }

    fn launch_web_app(&self, req: WebAppRequest) {
        let Some(anchor) = self.anchor() else {
            self.toast(&gettext("Mini Apps are not available in this build"));
            return;
        };

        match req {
            WebAppRequest::Named {
                bot_user_id,
                bot_username,
                web_app_short_name,
                start_parameter,
                ..
            } => {
                let Some(web_req) =
                    make_web_app_request(&anchor, &self.session, bot_user_id, bot_username, 0)
                else {
                    return;
                };
                ui::web_app_window::launch_web_app_link(
                    &anchor,
                    web_req,
                    web_app_short_name,
                    start_parameter,
                    false,
                );
            }
            WebAppRequest::Main {
                bot_user_id,
                bot_username,
                start_parameter,
                ..
            } => {
                let Some(web_req) =
                    make_web_app_request(&anchor, &self.session, bot_user_id, bot_username, 0)
                else {
                    return;
                };
                ui::web_app_window::launch_main_web_app(&anchor, web_req, start_parameter);
            }
            WebAppRequest::Attachment {
                bot_user_id,
                bot_username,
                url,
                ..
            } => {
                let Some(web_req) =
                    make_web_app_request(&anchor, &self.session, bot_user_id, bot_username, 0)
                else {
                    return;
                };
                ui::web_app_window::launch_chat_web_app(&anchor, web_req, url, None, None);
            }
        }
    }

    fn execute<'a>(&'a self, intent: NavigationIntent) -> Pin<Box<dyn Future<Output = ()> + 'a>> {
        Box::pin(async move {
            match intent {
                NavigationIntent::None => {}
                NavigationIntent::OpenExternalUrl { url } => {
                    self.open_external(&url);
                }
                NavigationIntent::OpenChat {
                    client_id,
                    chat_id,
                    jump_to_message_id,
                    open_profile,
                    model_chat,
                    toast,
                } => {
                    self.select_chat(client_id, chat_id);
                    if open_profile {
                        if let Some(chat) = model_chat.or_else(|| self.session.try_chat(chat_id)) {
                            self.show_profile(&chat);
                        }
                    }
                    if let Some(message_id) = jump_to_message_id {
                        self.jump_to_message(chat_id, message_id).await;
                    }
                    if let Some(message) = toast {
                        self.toast(&message);
                    }
                }
                NavigationIntent::ShowContacts => match self.ui_session() {
                    Some(session) => session.show_contacts(),
                    None => self.toast(&gettext("Contacts are not available here")),
                },
                NavigationIntent::BeginChatsSearch => match self.ui_session() {
                    Some(session) => session.begin_chats_search(),
                    None => self.toast(&gettext("Search is not available here")),
                },
                NavigationIntent::OpenPreferences { page } => match self.ui_session() {
                    Some(session) => session.show_preferences(page),
                    None => self.toast(&gettext("Settings are not available here")),
                },
                NavigationIntent::ShowStickerSet { set_id } => match self.anchor() {
                    Some(anchor) => ui::show_sticker_set_dialog(&anchor, &self.session, set_id),
                    None => self.toast(&gettext("Could not show the sticker set")),
                },
                NavigationIntent::LaunchWebApp(req) => {
                    self.launch_web_app(*req);
                }
                NavigationIntent::CopyToClipboard { text, toast } => {
                    if let Some(anchor) = self.anchor() {
                        anchor.clipboard().set_text(text.trim());
                        self.toast(&toast);
                    }
                }
                NavigationIntent::Toast(message) => {
                    self.toast(&message);
                }
                NavigationIntent::ConfirmAndExecute(confirm) => {
                    if let Some((client_id, chat_id)) = confirm.open_chat {
                        self.select_chat(client_id, chat_id);
                    }
                    if self
                        .confirm(&confirm.heading, &confirm.body, &confirm.confirm_label)
                        .await
                    {
                        let follow_up = LinkResolver::new(&self.session)
                            .execute_confirmed(confirm.action)
                            .await;
                        self.execute(follow_up).await;
                    }
                }
            }
        })
    }
}
