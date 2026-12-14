//! Unified deep-link router for `tg://` and `t.me/...` links.
//!
//! Entry points:
//!
//! * [`open_url`] — opens *any* URL clicked inside the application. Telegram links are
//!   resolved with `getInternalLinkType` and routed to the right UI action, everything else
//!   is handed to the desktop's default handler (via `gtk::UriLauncher`).
//! * [`dispatch_internal_link_type`] — for callers that already hold a resolved
//!   `tdlib::enums::InternalLinkType` (keyboard buttons, Mini Apps `web_app_open_tg_link`).
//! * [`set_web_app_launcher`] — hook registered at integration time by the Mini Apps module,
//!   so that this module has no compile-time dependency on the web view window.
//!
//! Reference: Unigram `MessageHelper.GetInternalLinkType` / `OpenTelegramUrl`.

#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::types::ChatId;
use crate::types::UserId;
use crate::ui;
use crate::utils;

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// Hosts that serve Telegram web links.
const TELEGRAM_WEB_HOSTS: &[&str] = &["t.me", "telegram.me", "telegram.dog", "telesco.pe"];

/// Schemes that may be handed to the desktop's default URI handler.
const SAFE_EXTERNAL_SCHEMES: &[&str] = &["http", "https", "mailto", "tel", "sms", "ftp", "ftps"];

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let n = prefix.len();
    if s.len() >= n && s.is_char_boundary(n) && s[..n].eq_ignore_ascii_case(prefix) {
        Some(&s[n..])
    } else {
        None
    }
}

/// Returns the part following `tg:` / `tg://` when `url` uses the `tg` scheme.
fn strip_tg_scheme(url: &str) -> Option<&str> {
    let rest = strip_prefix_ci(url.trim(), "tg:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

/// Splits an `http(s)://host/...` (or scheme-less `host/...`) URL into its lower-cased host
/// (without `www.`, userinfo and port) and the remaining tail (path, query, fragment).
fn split_web_url(url: &str) -> Option<(String, &str)> {
    let url = url.trim();
    let (explicit, rest) = if let Some(r) = strip_prefix_ci(url, "https://") {
        (true, r)
    } else if let Some(r) = strip_prefix_ci(url, "http://") {
        (true, r)
    } else {
        (false, url)
    };

    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() {
        return None;
    }
    // Scheme-less input must look like a bare host: `mailto:x`, `a@b` etc. are not.
    if !explicit && (authority.contains(':') || authority.contains('@')) {
        return None;
    }

    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or(host_port);
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").map(str::to_owned).unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some((host, tail))
    }
}

/// Whether `url` is a Telegram deep link: `tg:`/`tg://...` or a `t.me`-like web link
/// (with or without scheme, `www.` prefix, any letter case).
pub(crate) fn is_telegram_link(url: &str) -> bool {
    let url = url.trim();
    if strip_tg_scheme(url).is_some() {
        return true;
    }
    split_web_url(url)
        .map(|(host, _)| TELEGRAM_WEB_HOSTS.contains(&host.as_str()))
        .unwrap_or(false)
}

/// Makes sure a Telegram link carries a scheme TDLib accepts.
pub(crate) fn normalize_telegram_url(url: &str) -> String {
    let url = url.trim();
    if strip_tg_scheme(url).is_some()
        || strip_prefix_ci(url, "https://").is_some()
        || strip_prefix_ci(url, "http://").is_some()
    {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

/// Returns the URI scheme of `url`, if it has one (`host:port` is not a scheme).
fn url_scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }

    let lower = scheme.to_ascii_lowercase();
    if lower == "tg" || SAFE_EXTERNAL_SCHEMES.contains(&lower.as_str()) {
        return Some(scheme);
    }

    // `localhost:8080/path` is a host and a port, not a scheme.
    let after = &url[colon + 1..];
    let digits = after.chars().take_while(char::is_ascii_digit).count();
    if digits > 0
        && after[digits..]
            .chars()
            .next()
            .map_or(true, |c| matches!(c, '/' | '?' | '#'))
    {
        return None;
    }
    Some(scheme)
}

/// Validates / normalizes a non-Telegram URL before it is passed to the desktop.
/// Returns `None` for empty URLs and for schemes that must never be launched
/// (`file:`, `javascript:`, `tg:` loops, ...).
pub(crate) fn sanitize_external_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(|c| c.is_control()) {
        return None;
    }
    match url_scheme(url) {
        Some(scheme) => {
            let lower = scheme.to_ascii_lowercase();
            SAFE_EXTERNAL_SCHEMES
                .contains(&lower.as_str())
                .then(|| url.to_owned())
        }
        None => Some(format!("https://{url}")),
    }
}

/// Decodes `%XX` escapes (invalid escapes are kept verbatim).
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits `tg://path?query` into the lower-cased path and the raw query string.
fn split_tg_link(url: &str) -> Option<(String, &str)> {
    let rest = strip_tg_scheme(url)?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some((path.trim_matches('/').to_ascii_lowercase(), query))
}

/// Looks up `key` in a raw query string. The fragment is intentionally *not* split off:
/// `tg://search?query=#news` carries the `#` as part of the value.
fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// Links generated locally by `utils::parse_formatted_text` that TDLib does not know about,
/// plus the `tg://user?id=` / `tg://openmessage` forms used for mentions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocalLink {
    /// `tg://user?id=123` — text mention (`MentionName`).
    User(UserId),
    /// `tg://openmessage?user_id=..|chat_id=..[&message_id=..]`.
    OpenMessage {
        user_id: Option<UserId>,
        chat_id: Option<ChatId>,
        message_id: Option<i64>,
    },
    /// `tg://bot_command?command=/start@bot` — clickable `/command`.
    BotCommand(String),
    /// `tg://search?query=#hashtag` — hashtag / cashtag.
    Search(String),
    /// `tg://bank_card?number=...`.
    BankCard(String),
    /// `tg://timestamp?t=90` — media timestamp (seconds).
    Timestamp(i32),
}

/// Parses the application-internal `tg://` forms. Returns `None` for everything TDLib
/// should resolve itself (`tg://resolve`, `tg://join`, ...).
pub(crate) fn parse_local_link(url: &str) -> Option<LocalLink> {
    let (path, query) = split_tg_link(url)?;
    match path.as_str() {
        "user" => query_param(query, "id")?
            .trim()
            .parse::<UserId>()
            .ok()
            .filter(|id| *id > 0)
            .map(LocalLink::User),
        "openmessage" => {
            let parse = |key: &str| query_param(query, key).and_then(|v| v.trim().parse().ok());
            let user_id: Option<UserId> = parse("user_id").filter(|id| *id > 0);
            let chat_id: Option<ChatId> = parse("chat_id").filter(|id| *id != 0);
            let message_id: Option<i64> = parse("message_id").filter(|id| *id > 0);
            if user_id.is_none() && chat_id.is_none() {
                None
            } else {
                Some(LocalLink::OpenMessage {
                    user_id,
                    chat_id,
                    message_id,
                })
            }
        }
        "bot_command" => query_param(query, "command")
            .map(|c| c.trim().to_owned())
            .filter(|c| c.len() > 1 && c.starts_with('/') && !c.contains(char::is_whitespace))
            .map(LocalLink::BotCommand),
        "search" => query_param(query, "query")
            .filter(|q| !q.trim().is_empty())
            .map(LocalLink::Search),
        "bank_card" => query_param(query, "number")
            .filter(|n| !n.trim().is_empty())
            .map(LocalLink::BankCard),
        "timestamp" => query_param(query, "t")?
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|t| *t >= 0)
            .map(LocalLink::Timestamp),
        _ => None,
    }
}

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

    /// Waits (briefly) until TDLib's `updateNewChat` has reached the model.
    async fn wait_for_chat(&self, chat_id: ChatId) -> Option<model::Chat> {
        for _ in 0..40 {
            if let Some(chat) = self.session.try_chat(chat_id) {
                return Some(chat);
            }
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        None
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
        for _ in 0..30 {
            if let Some(history) = self.find_history(Some(chat_id)) {
                // Give the history model a moment to load its first page.
                glib::timeout_future(Duration::from_millis(300)).await;
                history.jump_to_message(message_id);
                return;
            }
            glib::timeout_future(Duration::from_millis(100)).await;
        }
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
                if let Err(err) = tdlib::functions::get_chat(info.chat_id, self.client_id()).await {
                    self.error_toast(&gettext("Could not open the chat"), &err);
                    return;
                }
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tg_scheme_links() {
        assert!(is_telegram_link("tg://resolve?domain=durov"));
        assert!(is_telegram_link("TG://resolve?domain=durov"));
        assert!(is_telegram_link("tg:resolve?domain=durov"));
        assert!(is_telegram_link("  tg://join?invite=abc  "));
        assert!(is_telegram_link("tg://user?id=123"));
        assert!(!is_telegram_link("tg://"));
        assert!(!is_telegram_link("tg:"));
        assert!(!is_telegram_link("tgx://resolve"));
    }

    #[test]
    fn detects_web_links() {
        assert!(is_telegram_link("https://t.me/durov"));
        assert!(is_telegram_link("http://telegram.me/durov"));
        assert!(is_telegram_link("https://telegram.dog/durov"));
        assert!(is_telegram_link("t.me/s/chan/123"));
        assert!(is_telegram_link("t.me/+AbCdEf"));
        assert!(is_telegram_link("telegram.me/addstickers/Cats"));
        assert!(is_telegram_link("https://www.t.me/durov"));
        assert!(is_telegram_link("HTTPS://T.ME/Durov"));
        assert!(is_telegram_link("https://t.me:443/durov?start=1#x"));
        assert!(is_telegram_link("https://telesco.pe/channel/5"));
        assert!(is_telegram_link("\t https://t.me/durov \n"));
    }

    #[test]
    fn rejects_non_telegram_links() {
        assert!(!is_telegram_link("https://example.com"));
        assert!(!is_telegram_link("https://example.com/t.me/durov"));
        assert!(!is_telegram_link("https://example.com/?u=https://t.me/x"));
        assert!(!is_telegram_link("https://t.me.evil.com/durov"));
        assert!(!is_telegram_link("https://evil-t.me/durov"));
        assert!(!is_telegram_link("https://t.me@evil.com/durov"));
        assert!(!is_telegram_link("mailto:someone@t.me"));
        assert!(!is_telegram_link("someone@t.me"));
        assert!(!is_telegram_link("tel:+123456"));
        assert!(!is_telegram_link("file:///etc/passwd"));
        assert!(!is_telegram_link("ftp://t.me/file"));
        assert!(!is_telegram_link(""));
        assert!(!is_telegram_link("   "));
    }

    #[test]
    fn userinfo_pointing_at_telegram_is_still_telegram() {
        // The *host* is t.me, `evil.com` is only the user name.
        assert!(is_telegram_link("https://evil.com@t.me/durov"));
    }

    #[test]
    fn normalizes_telegram_urls() {
        assert_eq!(normalize_telegram_url("t.me/durov"), "https://t.me/durov");
        assert_eq!(
            normalize_telegram_url(" https://t.me/durov "),
            "https://t.me/durov"
        );
        assert_eq!(
            normalize_telegram_url("tg://resolve?domain=x"),
            "tg://resolve?domain=x"
        );
        assert_eq!(normalize_telegram_url("http://t.me/x"), "http://t.me/x");
    }

    #[test]
    fn sanitizes_external_urls() {
        assert_eq!(
            sanitize_external_url("https://example.com/a?b=c"),
            Some("https://example.com/a?b=c".into())
        );
        assert_eq!(
            sanitize_external_url("  http://example.com  "),
            Some("http://example.com".into())
        );
        assert_eq!(
            sanitize_external_url("example.com/path"),
            Some("https://example.com/path".into())
        );
        assert_eq!(
            sanitize_external_url("localhost:8080/x"),
            Some("https://localhost:8080/x".into())
        );
        assert_eq!(
            sanitize_external_url("mailto:a@b.c"),
            Some("mailto:a@b.c".into())
        );
        assert_eq!(sanitize_external_url("tel:+123"), Some("tel:+123".into()));
        assert_eq!(sanitize_external_url("file:///etc/passwd"), None);
        assert_eq!(sanitize_external_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_external_url("tg://resolve?domain=x"), None);
        assert_eq!(sanitize_external_url(""), None);
        assert_eq!(sanitize_external_url("https://a.b/\nx"), None);
    }

    #[test]
    fn parses_user_mentions() {
        assert_eq!(
            parse_local_link("tg://user?id=123"),
            Some(LocalLink::User(123))
        );
        assert_eq!(parse_local_link("tg:user?id=42"), Some(LocalLink::User(42)));
        assert_eq!(parse_local_link("tg://user?id=abc"), None);
        assert_eq!(parse_local_link("tg://user?id=0"), None);
        assert_eq!(parse_local_link("tg://user?id=-5"), None);
        assert_eq!(parse_local_link("tg://user"), None);
    }

    #[test]
    fn parses_bot_commands() {
        assert_eq!(
            parse_local_link("tg://bot_command?command=/start"),
            Some(LocalLink::BotCommand("/start".into()))
        );
        assert_eq!(
            parse_local_link("tg://bot_command?command=/start@my_bot"),
            Some(LocalLink::BotCommand("/start@my_bot".into()))
        );
        assert_eq!(
            parse_local_link("tg://bot_command?command=%2Fhelp"),
            Some(LocalLink::BotCommand("/help".into()))
        );
        assert_eq!(parse_local_link("tg://bot_command?command=start"), None);
        assert_eq!(parse_local_link("tg://bot_command?command=/"), None);
        assert_eq!(parse_local_link("tg://bot_command"), None);
    }

    #[test]
    fn parses_search_bank_card_and_timestamp() {
        assert_eq!(
            parse_local_link("tg://search?query=#news"),
            Some(LocalLink::Search("#news".into()))
        );
        assert_eq!(
            parse_local_link("tg://search?query=$TON"),
            Some(LocalLink::Search("$TON".into()))
        );
        assert_eq!(parse_local_link("tg://search?query="), None);
        assert_eq!(
            parse_local_link("tg://bank_card?number=4111111111111111"),
            Some(LocalLink::BankCard("4111111111111111".into()))
        );
        assert_eq!(
            parse_local_link("tg://timestamp?t=90"),
            Some(LocalLink::Timestamp(90))
        );
        assert_eq!(parse_local_link("tg://timestamp?t=-1"), None);
    }

    #[test]
    fn parses_openmessage() {
        assert_eq!(
            parse_local_link("tg://openmessage?user_id=7&message_id=9"),
            Some(LocalLink::OpenMessage {
                user_id: Some(7),
                chat_id: None,
                message_id: Some(9)
            })
        );
        assert_eq!(
            parse_local_link("tg://openmessage?chat_id=-100123"),
            Some(LocalLink::OpenMessage {
                user_id: None,
                chat_id: Some(-100123),
                message_id: None
            })
        );
        assert_eq!(parse_local_link("tg://openmessage?message_id=9"), None);
    }

    #[test]
    fn leaves_tdlib_links_to_tdlib() {
        assert_eq!(parse_local_link("tg://resolve?domain=durov"), None);
        assert_eq!(parse_local_link("tg://join?invite=abc"), None);
        assert_eq!(parse_local_link("tg://msg?text=hi"), None);
        assert_eq!(parse_local_link("https://t.me/durov"), None);
        assert_eq!(parse_local_link("https://example.com"), None);
    }

    #[test]
    fn percent_decoding_is_lenient() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%2Fstart"), "/start");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%4"), "%4");
        assert_eq!(percent_decode("%d0%9f"), "П");
    }

    #[test]
    fn links_generated_by_utils_round_trip() {
        // These hrefs are produced by `utils::parse_formatted_text`.
        for (href, expected) in [
            ("tg://user?id=42", LocalLink::User(42)),
            (
                "tg://bot_command?command=/start",
                LocalLink::BotCommand("/start".into()),
            ),
            ("tg://search?query=#news", LocalLink::Search("#news".into())),
            (
                "tg://bank_card?number=4111",
                LocalLink::BankCard("4111".into()),
            ),
            ("tg://timestamp?t=12", LocalLink::Timestamp(12)),
        ] {
            assert_eq!(parse_local_link(href), Some(expected), "{href}");
            assert!(is_telegram_link(href));
        }
        // Mentions are resolved by TDLib.
        assert!(is_telegram_link("tg://resolve?domain=alice"));
        assert_eq!(parse_local_link("tg://resolve?domain=alice"), None);
    }
}
