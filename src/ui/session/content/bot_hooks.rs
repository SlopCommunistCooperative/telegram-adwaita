//! Integration hooks used by the bot UI (inline keyboards, reply keyboards, command menu).
//!
//! The bot widgets never talk directly to the link handler or to the Mini Apps
//! (WebApp) window. Instead they go through the two hooks in this module, which
//! the application wires at start-up:
//!
//! * [`set_url_opener`]: opens an arbitrary URL (e.g. `t.me` links are routed to
//!   the in-app link handler, everything else to the default browser).
//! * [`set_web_app_launcher`]: opens a Telegram Mini App.
//!
//! Without a registered hook, sensible fallbacks are used (the system URI
//! launcher for URLs, and the system browser for Mini Apps), so the widgets stay
//! functional on their own.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;

use crate::model;
use crate::ui;

/// Where a Mini App launch request originates from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum BotWebAppSource {
    /// An inline keyboard `web_app` button of the given message.
    InlineButton { message_id: i64 },
    /// A reply keyboard `web_app` button. The Mini App may answer with
    /// `web_app_data_send`, which must be forwarded to `send_web_app_data`.
    KeyboardButton,
    /// The bot menu button next to the message entry.
    MenuButton,
}

/// Everything needed to launch a Mini App.
#[derive(Clone, Debug)]
pub(crate) struct BotWebAppRequest {
    pub(crate) chat: model::Chat,
    pub(crate) bot_user_id: i64,
    pub(crate) url: String,
    /// The text of the button that triggered the launch.
    pub(crate) button_text: String,
    pub(crate) source: BotWebAppSource,
}

type UrlOpener = Rc<dyn Fn(&gtk::Widget, &str)>;
type WebAppLauncher = Rc<dyn Fn(&gtk::Widget, BotWebAppRequest)>;

thread_local! {
    static URL_OPENER: RefCell<Option<UrlOpener>> = const { RefCell::new(None) };
    static WEB_APP_LAUNCHER: RefCell<Option<WebAppLauncher>> = const { RefCell::new(None) };
}

/// Registers the function used to open URLs coming from bot buttons.
#[allow(dead_code)]
pub(crate) fn set_url_opener(opener: impl Fn(&gtk::Widget, &str) + 'static) {
    URL_OPENER.with(|slot| *slot.borrow_mut() = Some(Rc::new(opener)));
}

/// Registers the function used to launch Telegram Mini Apps from bot buttons.
#[allow(dead_code)]
pub(crate) fn set_web_app_launcher(launcher: impl Fn(&gtk::Widget, BotWebAppRequest) + 'static) {
    WEB_APP_LAUNCHER.with(|slot| *slot.borrow_mut() = Some(Rc::new(launcher)));
}

/// Opens `url`, going through the registered opener if any.
pub(crate) fn open_url(widget: &impl IsA<gtk::Widget>, url: &str) {
    let url = url.trim();
    if url.is_empty() {
        return;
    }

    let opener = URL_OPENER.with(|slot| slot.borrow().clone());
    match opener {
        Some(opener) => opener(widget.upcast_ref(), url),
        None => open_url_externally(widget, url),
    }
}

/// Launches a Mini App, going through the registered launcher if any.
pub(crate) fn open_web_app(widget: &impl IsA<gtk::Widget>, request: BotWebAppRequest) {
    let launcher = WEB_APP_LAUNCHER.with(|slot| slot.borrow().clone());
    match launcher {
        Some(launcher) => launcher(widget.upcast_ref(), request),
        None => open_url_externally(widget, &request.url),
    }
}

/// Opens a URL in the default application using `gtk::UriLauncher`.
pub(crate) fn open_url_externally(widget: &impl IsA<gtk::Widget>, url: &str) {
    let url = normalize_external_url(url);
    if url.is_empty() {
        return;
    }

    let window = widget.root().and_downcast::<gtk::Window>();
    let fallback_url = url.clone();
    gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, move |res| {
        if let Err(err) = res {
            log::warn!("UriLauncher failed ({err}), falling back to AppInfo");
            if let Err(err) =
                gio::AppInfo::launch_default_for_uri(&fallback_url, gio::AppLaunchContext::NONE)
            {
                log::warn!("Failed to open URI {fallback_url}: {err}");
            }
        }
    });
}

/// Depth-first search for the first descendant of `root` (including `root`) of type `T`
/// that satisfies `predicate`.
pub(crate) fn find_descendant<T: IsA<gtk::Widget>>(
    root: &gtk::Widget,
    predicate: &dyn Fn(&T) -> bool,
) -> Option<T> {
    if let Some(found) = root.downcast_ref::<T>() {
        if predicate(found) {
            return Some(found.clone());
        }
    }

    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_descendant(&c, predicate) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// Finds the `ChatActionBar` that belongs to `session`, starting from the root of `widget`.
pub(crate) fn find_chat_action_bar(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
) -> Option<ui::ChatActionBar> {
    let root: gtk::Widget = widget
        .root()
        .map(|r| r.upcast())
        .unwrap_or_else(|| widget.as_ref().clone());

    find_descendant::<ui::ChatActionBar>(&root, &|bar| {
        bar.chat().is_some_and(|c| c.session_() == *session)
    })
}

/// Selects `chat` in the sidebar, which makes the chat history show it.
/// Returns `false` if no sidebar could be found.
pub(crate) fn select_chat_in_sidebar(widget: &impl IsA<gtk::Widget>, chat: &model::Chat) -> bool {
    let sidebar = widget
        .ancestor(ui::Sidebar::static_type())
        .and_downcast::<ui::Sidebar>()
        .or_else(|| {
            let root: gtk::Widget = widget.root()?.upcast();
            find_descendant::<ui::Sidebar>(&root, &|_| true)
        });

    match sidebar {
        Some(sidebar) => {
            sidebar.set_selected_chat(Some(chat));
            true
        }
        None => false,
    }
}

/// Shows a modal confirmation dialog. Resolves to `true` if the user confirmed.
pub(crate) async fn confirm(
    widget: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    confirm_label: &str,
) -> bool {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("confirm")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("confirm", confirm_label);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);

    dialog.choose_future(Some(widget)).await == "confirm"
}

/// Shows a simple informational dialog with a single "OK" button.
pub(crate) fn show_info(widget: &impl IsA<gtk::Widget>, heading: Option<&str>, body: &str) {
    let dialog = adw::AlertDialog::new(heading, Some(body));
    dialog.add_response("ok", &gettext("OK"));
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("ok");
    dialog.present(Some(widget));
}

/// Adds a scheme to scheme-less URLs (`example.com/x` -> `https://example.com/x`).
pub(crate) fn normalize_external_url(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }

    // `scheme:` followed by something that is not a port number.
    let has_scheme = url.split_once(':').is_some_and(|(scheme, rest)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            && !rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    });

    if has_scheme {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_adds_https_to_bare_domains() {
        assert_eq!(
            normalize_external_url("example.com/x"),
            "https://example.com/x"
        );
        assert_eq!(
            normalize_external_url("  example.com "),
            "https://example.com"
        );
        assert_eq!(
            normalize_external_url("localhost:8080"),
            "https://localhost:8080"
        );
    }

    #[test]
    fn normalize_keeps_existing_schemes() {
        assert_eq!(
            normalize_external_url("https://t.me/bot"),
            "https://t.me/bot"
        );
        assert_eq!(
            normalize_external_url("tg://resolve?domain=x"),
            "tg://resolve?domain=x"
        );
        assert_eq!(normalize_external_url("mailto:a@b.c"), "mailto:a@b.c");
        assert_eq!(normalize_external_url(""), "");
    }
}
