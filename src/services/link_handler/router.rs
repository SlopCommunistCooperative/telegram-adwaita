use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use super::parser::is_telegram_link;
use super::parser::normalize_telegram_url;
use super::parser::parse_local_link;
use super::parser::sanitize_external_url;
use super::parser::strip_prefix_ci;
use super::parser::strip_tg_scheme;
use super::parser::LocalLink;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::types::ChatId;
use crate::types::UserId;
use crate::ui;
use crate::utils;

/// Preferences page name (see `ui::session::preferences`) for a settings deep link.
fn preferences_page_for_section(
    section: Option<&tdlib::enums::SettingsSection>,
) -> Option<&'static str> {
    use tdlib::enums::SettingsSection as S;
    match section? {
        S::Appearance(_) | S::Language(_) => Some("appearance"),
        S::Notifications(_) => Some("notifications"),
        S::PrivacyAndSecurity(_) | S::Devices(_) => Some("privacy"),
        S::DataAndStorage(_) | S::InAppBrowser(_) | S::PowerSaving(_) => Some("data"),
        S::ChatFolders(_) => Some("folders"),
        S::EditProfile(_) | S::QrCode(_) => Some("account"),
        _ => None,
    }
}

fn proxy_type_label(proxy_type: &tdlib::enums::ProxyType) -> &'static str {
    match proxy_type {
        tdlib::enums::ProxyType::Socks5(_) => "SOCKS5",
        tdlib::enums::ProxyType::Http(_) => "HTTP",
        tdlib::enums::ProxyType::Mtproto(_) => "MTProto",
    }
}

fn unix_now() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i32)
        .unwrap_or(0)
}

fn private_user_id(chat: &tdlib::types::Chat) -> Option<UserId> {
    match &chat.r#type {
        tdlib::enums::ChatType::Private(p) => Some(p.user_id),
        _ => None,
    }
}

/// Short grace for an `updateNewChat` that a `getChat` reply overtook on the main loop.
const CHAT_UPDATE_GRACE_TICKS: u32 = 10;
const CHAT_UPDATE_GRACE_TICK: Duration = Duration::from_millis(20);
/// How long to wait for a selected chat's history to be shown before jumping in it.
const HISTORY_WAIT_TICKS: u32 = 30;
const HISTORY_WAIT_TICK: Duration = Duration::from_millis(100);
/// Time for a freshly shown history to load its first page before a jump.
const HISTORY_SETTLE_DELAY: Duration = Duration::from_millis(300);

// ---------------------------------------------------------------------------
// Mini Apps hook
// ---------------------------------------------------------------------------

/// A request to launch a Mini App, produced by `WebApp` / `MainWebApp` /
/// `AttachmentMenuBot` deep links.
#[derive(Debug, Clone)]
pub(crate) enum WebAppRequest {
    /// `t.me/bot/app?startapp=...` — a named Mini App of a bot.
    Named {
        bot_user_id: UserId,
        bot_username: String,
        web_app_short_name: String,
        start_parameter: String,
        mode: tdlib::enums::WebAppOpenMode,
    },
    /// `t.me/bot?startapp=...` — the bot's main Mini App.
    Main {
        bot_user_id: UserId,
        bot_username: String,
        start_parameter: String,
        mode: tdlib::enums::WebAppOpenMode,
    },
    /// `tg://resolve?domain=bot&startattach` — attachment menu bot.
    Attachment {
        bot_user_id: UserId,
        bot_username: String,
        url: String,
        target_chat: tdlib::enums::TargetChat,
    },
}

type WebAppLauncher = dyn Fn(&gtk::Widget, &model::ClientStateSession, WebAppRequest);

thread_local! {
    static WEB_APP_LAUNCHER: RefCell<Option<Rc<WebAppLauncher>>> = const { RefCell::new(None) };
}

/// Registers the function that actually opens Mini Apps. Called once at integration time
/// by the Mini Apps module; until then Mini App links show an informative toast.
pub(crate) fn set_web_app_launcher<F>(launcher: F)
where
    F: Fn(&gtk::Widget, &model::ClientStateSession, WebAppRequest) + 'static,
{
    WEB_APP_LAUNCHER.with(|slot| *slot.borrow_mut() = Some(Rc::new(launcher)));
}

// ---------------------------------------------------------------------------
// Widget tree helpers
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Opens a non-Telegram URL in the desktop's default application. Never panics and
/// silently ignores a dismissed / cancelled launch.
pub(crate) fn open_external_url(parent: Option<&gtk::Window>, url: &str) {
    let Some(url) = sanitize_external_url(url) else {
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
    let ctx = Ctx::new(widget.upcast_ref(), session);
    utils::spawn(async move { ctx.open_url(url).await });
}

/// Routes an already resolved `InternalLinkType`. `original_url` is the link it came from
/// (used as an external fallback for link types that are not supported natively).
pub(crate) fn dispatch_internal_link_type(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    link: tdlib::enums::InternalLinkType,
    original_url: &str,
) {
    let ctx = Ctx::new(widget.upcast_ref(), session);
    let original_url = original_url.to_owned();
    utils::spawn(async move { ctx.dispatch(link, &original_url).await });
}

// ---------------------------------------------------------------------------
// Implementation
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Ctx {
    widget: glib::WeakRef<gtk::Widget>,
    session: model::ClientStateSession,
}

impl Ctx {
    fn new(widget: &gtk::Widget, session: &model::ClientStateSession) -> Self {
        Self {
            widget: widget.downgrade(),
            session: session.clone(),
        }
    }

    fn client_id(&self) -> i32 {
        self.session.client_().id()
    }

    /// A widget that is still part of a window, falling back to any application window.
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
                .ancestor(ui::Session::static_type())
                .and_downcast::<ui::Session>()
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

    /// The currently displayed chat history (optionally of a specific chat).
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

    fn error_toast(&self, context: &str, err: &tdlib::types::Error) {
        log::warn!("{context}: {err:?}");
        if err.message.is_empty() {
            self.toast(context);
        } else {
            self.toast(&format!("{context}: {}", err.message));
        }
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

    // ---- chat helpers ----------------------------------------------------

    /// Returns the model chat once TDLib's `updateNewChat` has reached the session.
    ///
    /// Instead of blindly polling, this asks TDLib for the chat: TDLib sends
    /// `updateNewChat` before it answers `getChat`, so the chat is known once the
    /// reply arrives. Only if the reply overtook the update on the main loop is a
    /// few short ticks of grace given.
    async fn wait_for_chat(&self, chat_id: ChatId) -> Option<model::Chat> {
        if let Some(chat) = self.session.try_chat(chat_id) {
            return Some(chat);
        }
        if let Err(err) = tdlib::functions::get_chat(chat_id, self.client_id()).await {
            log::warn!("getChat({chat_id}) failed: {err:?}");
            return None;
        }
        for _ in 0..CHAT_UPDATE_GRACE_TICKS {
            if let Some(chat) = self.session.try_chat(chat_id) {
                return Some(chat);
            }
            glib::timeout_future(CHAT_UPDATE_GRACE_TICK).await;
        }
        let chat = self.session.try_chat(chat_id);
        if chat.is_none() {
            log::warn!("Chat {chat_id} did not reach the session");
        }
        chat
    }

    /// Selects the chat in the sidebar / content area.
    async fn open_chat(&self, chat_id: ChatId) -> Option<model::Chat> {
        let chat = self.wait_for_chat(chat_id).await?;
        if let Some(anchor) = self.anchor() {
            let target = (self.client_id(), chat_id).to_variant();
            if let Err(err) = anchor.activate_action("app.select-chat", Some(&target)) {
                log::warn!("Failed to select chat {chat_id}: {err}");
            }
        }
        Some(chat)
    }

    async fn open_user_chat(&self, user_id: UserId) -> Option<model::Chat> {
        match tdlib::functions::create_private_chat(user_id, false, self.client_id()).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => self.open_chat(chat.id).await,
            Err(err) => {
                self.error_toast(&gettext("Could not open the chat"), &err);
                None
            }
        }
    }

    async fn jump_to_message(&self, chat_id: ChatId, message_id: i64) {
        if message_id <= 0 {
            return;
        }
        // There is no "history ready" signal to await: wait (bounded) for the selected
        // chat's history to be shown, then let its first page settle before jumping.
        for _ in 0..HISTORY_WAIT_TICKS {
            if let Some(history) = self.find_history(Some(chat_id)) {
                glib::timeout_future(HISTORY_SETTLE_DELAY).await;
                // The user may have switched chats while we waited.
                if history.chat().is_some_and(|chat| chat.id() == chat_id) {
                    history.jump_to_message(message_id);
                }
                return;
            }
            glib::timeout_future(HISTORY_WAIT_TICK).await;
        }
        log::warn!("Chat {chat_id} was not shown; cannot jump to message {message_id}");
    }

    fn show_profile(&self, chat: &model::Chat) {
        ui::ChatInfoWindow::new(&self.parent_window(), chat).present();
    }

    async fn resolve_public_chat(&self, username: &str) -> Option<tdlib::types::Chat> {
        let username = username.trim().trim_start_matches('@').to_owned();
        if username.is_empty() {
            return None;
        }
        match tdlib::functions::search_public_chat(username.clone(), self.client_id()).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => Some(chat),
            Err(err) => {
                log::warn!("search_public_chat({username}) failed: {err:?}");
                self.toast(&gettext_f(
                    "“@{username}” was not found",
                    &[("username", &username)],
                ));
                None
            }
        }
    }

    async fn set_draft(&self, chat_id: ChatId, text: &str) {
        if text.is_empty() {
            return;
        }
        let draft = tdlib::types::DraftMessage {
            reply_to: None,
            date: unix_now(),
            input_message_text: tdlib::enums::InputMessageContent::InputMessageText(
                tdlib::types::InputMessageText {
                    text: tdlib::types::FormattedText {
                        text: text.to_owned(),
                        entities: vec![],
                    },
                    link_preview_options: None,
                    clear_draft: false,
                },
            ),
            effect_id: 0,
            suggested_post_info: None,
        };
        if let Err(err) =
            tdlib::functions::set_chat_draft_message(chat_id, None, Some(draft), self.client_id())
                .await
        {
            log::warn!("Failed to set draft in chat {chat_id}: {err:?}");
        }
    }

    fn open_preferences(&self, page: Option<&str>) {
        let Some(session) = self.ui_session() else {
            self.toast(&gettext("Settings are not available here"));
            return;
        };
        let dialog = ui::PreferencesDialog::new(&session);
        if let Some(page) = page {
            dialog.set_visible_page_name(page);
        }
        dialog.present(Some(&session));
    }

    fn launch_web_app(&self, request: WebAppRequest) {
        let launcher = WEB_APP_LAUNCHER.with(|slot| slot.borrow().clone());
        match (launcher, self.anchor()) {
            (Some(launcher), Some(anchor)) => launcher(&anchor, &self.session, request),
            _ => self.toast(&gettext("Mini Apps are not available in this build")),
        }
    }

    fn unsupported(&self, original_url: &str) {
        let is_web = strip_prefix_ci(original_url.trim(), "http://").is_some()
            || strip_prefix_ci(original_url.trim(), "https://").is_some();
        if is_web {
            self.open_external(original_url);
        } else {
            self.toast(&gettext("This link type is not supported yet"));
        }
    }

    // ---- routing ---------------------------------------------------------

    async fn open_url(&self, url: String) {
        let url = url.trim().to_owned();
        if url.is_empty() {
            return;
        }

        if let Some(local) = parse_local_link(&url) {
            self.handle_local(local).await;
            return;
        }

        if !is_telegram_link(&url) {
            self.open_external(&url);
            return;
        }

        let normalized = normalize_telegram_url(&url);
        match tdlib::functions::get_internal_link_type(normalized.clone(), self.client_id()).await {
            Ok(link) => self.dispatch(link, &normalized).await,
            Err(err) => {
                log::warn!("getInternalLinkType({normalized}) failed: {err:?}");
                if strip_tg_scheme(&normalized).is_some() {
                    self.toast(&gettext("This link is not valid"));
                } else {
                    self.open_external(&normalized);
                }
            }
        }
    }

    async fn handle_local(&self, link: LocalLink) {
        match link {
            LocalLink::User(user_id) => {
                self.open_user_chat(user_id).await;
            }
            LocalLink::OpenMessage {
                user_id,
                chat_id,
                message_id,
            } => {
                let chat = match (chat_id, user_id) {
                    (Some(chat_id), _) => {
                        match tdlib::functions::get_chat(chat_id, self.client_id()).await {
                            Ok(tdlib::enums::Chat::Chat(chat)) => self.open_chat(chat.id).await,
                            Err(err) => {
                                self.error_toast(&gettext("Could not open the chat"), &err);
                                None
                            }
                        }
                    }
                    (None, Some(user_id)) => self.open_user_chat(user_id).await,
                    (None, None) => None,
                };
                if let (Some(chat), Some(message_id)) = (chat, message_id) {
                    self.jump_to_message(chat.id(), message_id).await;
                }
            }
            LocalLink::BotCommand(command) => self.send_command(&command).await,
            LocalLink::Search(_) => match self.ui_session() {
                Some(session) => {
                    let _ = session.activate_action("session.begin-chats-search", None);
                }
                None => self.toast(&gettext("Search is not available here")),
            },
            LocalLink::BankCard(number) => {
                if let Some(anchor) = self.anchor() {
                    anchor.clipboard().set_text(number.trim());
                    self.toast(&gettext("Card number copied"));
                }
            }
            LocalLink::Timestamp(_) => {}
        }
    }

    /// Sends a clicked `/command` into the chat it was clicked in.
    async fn send_command(&self, command: &str) {
        let Some(chat) = self.find_history(None).and_then(|h| h.chat()) else {
            self.toast(&gettext("Open a chat to send a command"));
            return;
        };
        let content =
            tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text: command.to_owned(),
                    entities: vec![],
                },
                link_preview_options: None,
                clear_draft: false,
            });
        if let Err(err) =
            tdlib::functions::send_message(chat.id(), None, None, None, content, self.client_id())
                .await
        {
            self.error_toast(&gettext("Could not send the command"), &err);
        }
    }

    async fn dispatch(&self, link: tdlib::enums::InternalLinkType, original_url: &str) {
        use tdlib::enums::InternalLinkType as L;

        match link {
            L::PublicChat(d) => {
                let Some(chat) = self.resolve_public_chat(&d.chat_username).await else {
                    return;
                };
                self.set_draft(chat.id, &d.draft_text).await;
                match self.open_chat(chat.id).await {
                    Some(model_chat) => {
                        if d.open_profile {
                            self.show_profile(&model_chat);
                        }
                    }
                    None => self.toast(&gettext("Could not open the chat")),
                }
            }
            L::DirectMessagesChat(d) => {
                if let Some(chat) = self.resolve_public_chat(&d.channel_username).await {
                    if self.open_chat(chat.id).await.is_none() {
                        self.toast(&gettext("Could not open the chat"));
                    }
                }
            }
            L::Message(d) => self.open_message_link(&d.url).await,
            L::MessageDraft(d) => match self.find_history(None).and_then(|h| h.chat()) {
                Some(chat) => self.set_draft(chat.id(), &d.text.text).await,
                None => self.toast(&gettext("Open a chat to insert the shared text")),
            },
            L::ChatInvite(d) => self.handle_chat_invite(d.invite_link).await,
            L::ChatFolderInvite(d) => self.handle_folder_invite(d.invite_link).await,
            L::BotStart(d) => self.handle_bot_start(d).await,
            L::BotStartInGroup(d) => {
                if let Some(chat) = self.resolve_public_chat(&d.bot_username).await {
                    self.open_chat(chat.id).await;
                    self.toast(&gettext(
                        "To add this bot to a group, open its profile and choose “Add to Group”",
                    ));
                }
            }
            L::BotAddToChannel(d) => {
                if let Some(chat) = self.resolve_public_chat(&d.bot_username).await {
                    self.open_chat(chat.id).await;
                    self.toast(&gettext(
                        "To add this bot to a channel, open its profile and choose “Add to Channel”",
                    ));
                }
            }
            L::WebApp(d) => {
                if let Some(bot_user_id) = self.resolve_bot(&d.bot_username).await {
                    self.launch_web_app(WebAppRequest::Named {
                        bot_user_id,
                        bot_username: d.bot_username,
                        web_app_short_name: d.web_app_short_name,
                        start_parameter: d.start_parameter,
                        mode: d.mode,
                    });
                }
            }
            L::MainWebApp(d) => {
                if let Some(bot_user_id) = self.resolve_bot(&d.bot_username).await {
                    self.launch_web_app(WebAppRequest::Main {
                        bot_user_id,
                        bot_username: d.bot_username,
                        start_parameter: d.start_parameter,
                        mode: d.mode,
                    });
                }
            }
            L::AttachmentMenuBot(d) => {
                let d = *d;
                if let Some(bot_user_id) = self.resolve_bot(&d.bot_username).await {
                    self.launch_web_app(WebAppRequest::Attachment {
                        bot_user_id,
                        bot_username: d.bot_username,
                        url: d.url,
                        target_chat: d.target_chat,
                    });
                }
            }
            L::StickerSet(d) => self.handle_sticker_set(&d.sticker_set_name).await,
            L::Proxy(d) => self.handle_proxy(d.proxy).await,
            L::UserPhoneNumber(d) => {
                let phone = d.phone_number.trim().trim_start_matches('+').to_owned();
                match tdlib::functions::search_user_by_phone_number(phone, false, self.client_id())
                    .await
                {
                    Ok(tdlib::enums::User::User(user)) => {
                        match tdlib::functions::create_private_chat(
                            user.id,
                            false,
                            self.client_id(),
                        )
                        .await
                        {
                            Ok(tdlib::enums::Chat::Chat(chat)) => {
                                self.set_draft(chat.id, &d.draft_text).await;
                                if let Some(model_chat) = self.open_chat(chat.id).await {
                                    if d.open_profile {
                                        self.show_profile(&model_chat);
                                    }
                                }
                            }
                            Err(err) => self.error_toast(&gettext("Could not open the chat"), &err),
                        }
                    }
                    Err(err) => self.error_toast(&gettext("User not found"), &err),
                }
            }
            L::SavedMessages => {
                let me = self.session.me_().id();
                self.open_user_chat(me).await;
            }
            L::Search => match self.ui_session() {
                Some(session) => {
                    let _ = session.activate_action("session.begin-chats-search", None);
                }
                None => self.toast(&gettext("Search is not available here")),
            },
            L::ContactsPage(_) | L::NewPrivateChat => match self.ui_session() {
                Some(session) => {
                    let _ = session.activate_action("session.show-contacts", None);
                }
                None => self.toast(&gettext("Contacts are not available here")),
            },
            L::Settings(d) => {
                self.open_preferences(preferences_page_for_section(d.section.as_ref()))
            }
            L::Theme(_) | L::LanguagePack(_) => self.open_preferences(Some("appearance")),
            L::MyProfilePage(_) => self.open_preferences(Some("account")),
            L::InstantView(d) => {
                let target = if d.fallback_url.is_empty() {
                    d.url
                } else {
                    d.fallback_url
                };
                self.open_external(&target);
            }
            L::UnknownDeepLink(_) => self.unsupported(original_url),
            L::NewGroupChat | L::NewChannelChat => {
                self.toast(&gettext("Creating chats from links is not supported yet"))
            }
            // Stories, gifts, invoices, premium/stars purchases, passport, group calls,
            // games, boosts, backgrounds, ... have no native UI yet. They must never panic:
            // fall back to the browser for web links, a friendly toast otherwise.
            _ => self.unsupported(original_url),
        }
    }

    /// Resolves a bot username to its user id (also shows a toast on failure).
    async fn resolve_bot(&self, username: &str) -> Option<UserId> {
        let chat = self.resolve_public_chat(username).await?;
        match private_user_id(&chat) {
            Some(id) => Some(id),
            None => {
                self.toast(&gettext("This link does not point to a bot"));
                None
            }
        }
    }

    async fn open_message_link(&self, url: &str) {
        match tdlib::functions::get_message_link_info(url.to_owned(), self.client_id()).await {
            Ok(tdlib::enums::MessageLinkInfo::MessageLinkInfo(info)) => {
                if info.chat_id == 0 {
                    self.toast(&gettext("This message is not accessible"));
                    return;
                }
                // Make sure TDLib has handed the chat object to us.
                if self.open_chat(info.chat_id).await.is_none() {
                    self.toast(&gettext("Could not open the chat"));
                    return;
                }
                match info.message {
                    Some(message) => self.jump_to_message(info.chat_id, message.id).await,
                    None => self.toast(&gettext("The message is no longer available")),
                }
            }
            Err(err) => self.error_toast(&gettext("Could not open the message link"), &err),
        }
    }

    async fn handle_chat_invite(&self, invite_link: String) {
        let info =
            match tdlib::functions::check_chat_invite_link(invite_link.clone(), self.client_id())
                .await
            {
                Ok(tdlib::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(info)) => info,
                Err(err) => {
                    self.error_toast(&gettext("This invite link is invalid or has expired"), &err);
                    return;
                }
            };

        // Already a member (or otherwise has access): just open the chat.
        if info.chat_id != 0 && info.accessible_for == 0 {
            if self.open_chat(info.chat_id).await.is_none() {
                self.toast(&gettext("Could not open the chat"));
            }
            return;
        }

        let members = info.member_count.max(0);
        let mut body = ngettext_f(
            "{count} member",
            "{count} members",
            members as u32,
            &[("count", &members.to_string())],
        );
        if !info.description.is_empty() {
            body.push_str("\n\n");
            body.push_str(&info.description);
        }
        let (heading, label) = if info.creates_join_request {
            (
                gettext_f("Request to join “{title}”?", &[("title", &info.title)]),
                gettext("Request to Join"),
            )
        } else {
            (
                gettext_f("Join “{title}”?", &[("title", &info.title)]),
                gettext("Join"),
            )
        };

        if !self.confirm(&heading, &body, &label).await {
            return;
        }

        match tdlib::functions::join_chat_by_invite_link(invite_link, self.client_id()).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => {
                if self.open_chat(chat.id).await.is_none() {
                    self.toast(&gettext("Joined, but the chat could not be opened"));
                }
            }
            Err(err) if err.message.contains("INVITE_REQUEST_SENT") => {
                self.toast(&gettext("Join request sent"));
            }
            Err(err) => self.error_toast(&gettext("Could not join the chat"), &err),
        }
    }

    async fn handle_folder_invite(&self, invite_link: String) {
        let info = match tdlib::functions::check_chat_folder_invite_link(
            invite_link.clone(),
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::ChatFolderInviteLinkInfo::ChatFolderInviteLinkInfo(info)) => info,
            Err(err) => {
                self.error_toast(&gettext("This folder link is invalid or has expired"), &err);
                return;
            }
        };

        if info.missing_chat_ids.is_empty() {
            self.toast(&gettext("You already have this folder"));
            return;
        }

        let name = info.chat_folder_info.name.text.text.clone();
        let count = info.missing_chat_ids.len();
        let heading = gettext_f("Add folder “{name}”?", &[("name", &name)]);
        let body = ngettext_f(
            "{count} chat will be added to your chat list.",
            "{count} chats will be added to your chat list.",
            count as u32,
            &[("count", &count.to_string())],
        );
        if !self.confirm(&heading, &body, &gettext("Add Folder")).await {
            return;
        }

        match tdlib::functions::add_chat_folder_by_invite_link(
            invite_link,
            info.missing_chat_ids,
            self.client_id(),
        )
        .await
        {
            Ok(()) => self.toast(&gettext("Folder added")),
            Err(err) => self.error_toast(&gettext("Could not add the folder"), &err),
        }
    }

    async fn handle_bot_start(&self, d: tdlib::types::InternalLinkTypeBotStart) {
        let Some(chat) = self.resolve_public_chat(&d.bot_username).await else {
            return;
        };
        let bot_user_id = private_user_id(&chat);

        if self.open_chat(chat.id).await.is_none() {
            self.toast(&gettext("Could not open the chat"));
            return;
        }
        let Some(bot_user_id) = bot_user_id else {
            return;
        };

        let start = if d.autostart {
            true
        } else if !d.start_parameter.is_empty() {
            let heading = gettext_f("Start @{bot}?", &[("bot", &d.bot_username)]);
            self.confirm(
                &heading,
                &gettext("The bot will receive the parameter from this link."),
                &gettext("Start"),
            )
            .await
        } else {
            false
        };

        if start {
            if let Err(err) = tdlib::functions::send_bot_start_message(
                bot_user_id,
                chat.id,
                d.start_parameter,
                self.client_id(),
            )
            .await
            {
                self.error_toast(&gettext("Could not start the bot"), &err);
            }
        }
    }

    async fn handle_sticker_set(&self, name: &str) {
        match tdlib::functions::search_sticker_set(name.to_owned(), false, self.client_id()).await {
            Ok(tdlib::enums::StickerSet::StickerSet(set)) => match self.anchor() {
                Some(anchor) => ui::show_sticker_set_dialog(&anchor, &self.session, set.id),
                None => self.toast(&gettext("Could not show the sticker set")),
            },
            Err(err) => self.error_toast(&gettext("Sticker set not found"), &err),
        }
    }

    async fn handle_proxy(&self, proxy: Option<tdlib::types::Proxy>) {
        let Some(proxy) = proxy else {
            self.toast(&gettext("This proxy link is not valid"));
            return;
        };

        let server = format!("{}:{}", proxy.server, proxy.port);
        let heading = gettext("Add Proxy?");
        let body = gettext_f(
            "Connect through the {kind} proxy server {server}?",
            &[
                ("kind", proxy_type_label(&proxy.r#type)),
                ("server", &server),
            ],
        );
        if !self
            .confirm(&heading, &body, &gettext("Add and Enable"))
            .await
        {
            return;
        }

        match tdlib::functions::add_proxy(proxy, true, self.client_id()).await {
            Ok(_) => self.toast(&gettext("Proxy added and enabled")),
            Err(err) => self.error_toast(&gettext("Could not add the proxy"), &err),
        }
    }
}
