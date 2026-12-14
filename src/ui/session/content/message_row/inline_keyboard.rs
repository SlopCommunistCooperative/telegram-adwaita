//! Inline keyboards (`ReplyMarkup::InlineKeyboard`) rendered below the message text.
//!
//! The keyboard is a plain `gtk::Box` owned by the `MessageBubble`. It is cleared and
//! re-populated every time the bubble is (re)bound to a message or the message's
//! reply markup changes, so ListView recycling never leaks widgets or signal handlers:
//! every button closure only holds a weak reference to the message.

use std::cell::Cell;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use super::super::bot_hooks;
use super::super::choose_chats_dialog::ChooseChatsDialog;
use super::super::choose_chats_dialog::ChooseChatsFilter;
use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

const CSS: &str = "
button.inline-keyboard-button {
    min-height: 26px;
    padding: 2px 8px;
    border-radius: 9px;
    font-size: 0.92em;
    font-weight: 500;
    background-color: alpha(currentColor, 0.09);
}
button.inline-keyboard-button:hover {
    background-color: alpha(currentColor, 0.16);
}
button.inline-keyboard-button:active {
    background-color: alpha(currentColor, 0.22);
}
button.inline-keyboard-button.kb-primary {
    color: @accent_color;
    background-color: alpha(@accent_bg_color, 0.20);
}
button.inline-keyboard-button.kb-danger {
    color: @destructive_color;
    background-color: alpha(@destructive_bg_color, 0.20);
}
button.inline-keyboard-button.kb-success {
    color: @success_color;
    background-color: alpha(@success_bg_color, 0.20);
}
.inline-keyboard-corner-icon {
    opacity: 0.55;
}
";

thread_local! {
    static CSS_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// Installs the keyboard CSS once per process.
fn ensure_css() {
    if CSS_INSTALLED.with(|installed| installed.replace(true)) {
        return;
    }
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// Returns the non-empty rows of a keyboard, preserving their order.
pub(crate) fn visible_rows<T>(rows: &[Vec<T>]) -> Vec<&[T]> {
    rows.iter()
        .filter(|row| !row.is_empty())
        .map(|row| row.as_slice())
        .collect()
}

/// The small icon shown in the corner of buttons that do not simply send a callback.
pub(crate) fn corner_icon(kind: &tdlib::enums::InlineKeyboardButtonType) -> Option<&'static str> {
    use tdlib::enums::InlineKeyboardButtonType as T;

    match kind {
        T::Url(_) | T::LoginUrl(_) => Some("adw-external-link-symbolic"),
        T::WebApp(_) => Some("view-app-grid-symbolic"),
        T::SwitchInline(_) => Some("edit-find-symbolic"),
        T::CopyText(_) => Some("edit-copy-symbolic"),
        T::User(_) => Some("avatar-default-symbolic"),
        _ => None,
    }
}

fn style_class(style: &tdlib::enums::ButtonStyle) -> Option<&'static str> {
    use tdlib::enums::ButtonStyle::*;

    match style {
        Primary => Some("kb-primary"),
        Danger => Some("kb-danger"),
        Success => Some("kb-success"),
        _ => None,
    }
}

/// Builds the text to prefill into the message entry for a `SwitchInline` button.
pub(crate) fn inline_query_text(bot_username: &str, query: &str) -> String {
    if query.is_empty() {
        format!("@{bot_username} ")
    } else {
        format!("@{bot_username} {query}")
    }
}

/// Removes all buttons from `container`.
pub(crate) fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// (Re)builds the keyboard of `message` inside `container`.
/// Leaves the container empty if the message has no inline keyboard.
pub(crate) fn populate(container: &gtk::Box, message: &model::Message) {
    clear(container);

    let Some(tdlib::enums::ReplyMarkup::InlineKeyboard(markup)) = message.reply_markup() else {
        return;
    };

    ensure_css();

    for row in visible_rows(&markup.rows) {
        let row_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .homogeneous(true)
            .build();

        for button in row {
            row_box.append(&build_button(message, button));
        }
        container.append(&row_box);
    }
}

fn build_button(
    message: &model::Message,
    data: &tdlib::types::InlineKeyboardButton,
) -> gtk::Button {
    let label = gtk::Label::builder()
        .label(data.text.as_str())
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(28)
        .hexpand(true)
        .build();

    let button = gtk::Button::builder()
        .css_classes(["inline-keyboard-button"])
        .hexpand(true)
        .tooltip_text(data.text.as_str())
        .build();

    if let Some(class) = style_class(&data.style) {
        button.add_css_class(class);
    }

    if let Some(icon_name) = corner_icon(&data.r#type) {
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&label));

        let icon = gtk::Image::builder()
            .icon_name(icon_name)
            .pixel_size(10)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .css_classes(["inline-keyboard-corner-icon"])
            .build();
        overlay.add_overlay(&icon);
        button.set_child(Some(&overlay));
    } else {
        button.set_child(Some(&label));
    }

    let kind = data.r#type.clone();
    let text = data.text.clone();
    button.connect_clicked(clone!(
        #[weak]
        message,
        move |button| {
            let kind = kind.clone();
            let text = text.clone();
            let button = button.clone();
            utils::spawn(clone!(
                #[weak]
                message,
                async move {
                    handle_press(&button, &message, kind, &text).await;
                }
            ));
        }
    ));

    button
}

/// Replaces the button content with a spinner until dropped.
struct BusyGuard {
    button: gtk::Button,
    child: Option<gtk::Widget>,
}

impl BusyGuard {
    fn new(button: &gtk::Button) -> Self {
        let child = button.child();
        button.set_child(Some(&gtk::Spinner::builder().spinning(true).build()));
        button.set_sensitive(false);
        Self {
            button: button.clone(),
            child,
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.button.set_child(self.child.as_ref());
        self.button.set_sensitive(true);
    }
}

/// The bot that is responsible for the keyboard of `message`.
fn bot_user(message: &model::Message) -> Option<model::User> {
    let session = message.chat()?.session_();
    let via_bot = message.via_bot_user_id();
    if via_bot != 0 {
        if let Some(user) = session.try_user(via_bot) {
            return Some(user);
        }
    }
    message.sender().as_user().cloned()
}

async fn handle_press(
    button: &gtk::Button,
    message: &model::Message,
    kind: tdlib::enums::InlineKeyboardButtonType,
    text: &str,
) {
    use tdlib::enums::InlineKeyboardButtonType as T;

    match kind {
        T::Url(data) => bot_hooks::open_url(button, &data.url),
        T::LoginUrl(data) => login_url(button, message, data).await,
        T::WebApp(data) => open_web_app(button, message, data.url, text),
        T::Callback(data) => {
            let payload =
                tdlib::enums::CallbackQueryPayload::Data(tdlib::types::CallbackQueryPayloadData {
                    data: data.data,
                });
            callback_query(button, message, payload).await;
        }
        T::CallbackWithPassword(data) => {
            let Some(password) = prompt_password(button).await else {
                return;
            };
            let payload = tdlib::enums::CallbackQueryPayload::DataWithPassword(
                tdlib::types::CallbackQueryPayloadDataWithPassword {
                    password,
                    data: data.data,
                },
            );
            callback_query(button, message, payload).await;
        }
        T::CallbackGame => {
            let tdlib::enums::MessageContent::MessageGame(content) = message.content().0 else {
                utils::show_toast(button, gettext("This game is not available"));
                return;
            };
            let payload =
                tdlib::enums::CallbackQueryPayload::Game(tdlib::types::CallbackQueryPayloadGame {
                    game_short_name: content.game.short_name,
                });
            callback_query(button, message, payload).await;
        }
        T::SwitchInline(data) => switch_inline(button, message, data).await,
        T::Buy => {
            utils::show_toast(
                button,
                gettext(
                    "Payments are not supported yet. Open this message on another device to pay.",
                ),
            );
        }
        T::User(data) => open_user(button, message, data.user_id).await,
        T::CopyText(data) => {
            button.clipboard().set_text(&data.text);
            utils::show_toast(button, gettext("Copied to clipboard"));
        }
    }
}

fn open_web_app(button: &gtk::Button, message: &model::Message, url: String, text: &str) {
    let (Some(chat), Some(bot)) = (message.chat(), bot_user(message)) else {
        bot_hooks::open_url_externally(button, &url);
        return;
    };

    bot_hooks::open_web_app(
        button,
        bot_hooks::BotWebAppRequest {
            chat,
            bot_user_id: bot.id(),
            url,
            button_text: text.to_owned(),
            source: bot_hooks::BotWebAppSource::InlineButton {
                message_id: message.id(),
            },
        },
    );
}

async fn callback_query(
    button: &gtk::Button,
    message: &model::Message,
    payload: tdlib::enums::CallbackQueryPayload,
) {
    let Some(chat) = message.chat() else {
        return;
    };
    let client_id = chat.session_().client_().id();

    let result = {
        let _busy = BusyGuard::new(button);
        tdlib::functions::get_callback_query_answer(chat.id(), message.id(), payload, client_id)
            .await
    };

    match result {
        Ok(tdlib::enums::CallbackQueryAnswer::CallbackQueryAnswer(answer)) => {
            show_callback_answer(button, answer);
        }
        Err(e) => {
            log::warn!("Callback query failed: {e:?}");
            let text = if e.message.contains("PASSWORD_HASH_INVALID") {
                gettext("Incorrect password")
            } else {
                gettext_f("The bot did not respond: {error}", &[("error", &e.message)])
            };
            utils::show_toast(button, text);
        }
    }
}

fn show_callback_answer(button: &gtk::Button, answer: tdlib::types::CallbackQueryAnswer) {
    if !answer.text.is_empty() {
        if answer.show_alert {
            bot_hooks::show_info(button, None, &answer.text);
        } else {
            utils::show_toast(button, answer.text.as_str());
        }
    }

    if !answer.url.is_empty() {
        bot_hooks::open_url(button, &answer.url);
    }
}

/// Asks for the 2FA cloud password. Resolves to `None` if the dialog was cancelled.
async fn prompt_password(button: &gtk::Button) -> Option<String> {
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .build();

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Enter Your Password"))
        .body(gettext(
            "This action requires your two-step verification password.",
        ))
        .default_response("ok")
        .close_response("cancel")
        .extra_child(&entry)
        .build();
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("ok", &gettext("Continue"));
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);

    if dialog.choose_future(Some(button)).await != "ok" {
        return None;
    }

    let password = entry.text().to_string();
    (!password.is_empty()).then_some(password)
}

async fn login_url(
    button: &gtk::Button,
    message: &model::Message,
    data: tdlib::types::InlineKeyboardButtonTypeLoginUrl,
) {
    let Some(chat) = message.chat() else {
        return;
    };
    let chat_id = chat.id();
    let message_id = message.id();
    let client_id = chat.session_().client_().id();

    let info = {
        let _busy = BusyGuard::new(button);
        tdlib::functions::get_login_url_info(chat_id, message_id, data.id, client_id).await
    };

    match info {
        Ok(tdlib::enums::LoginUrlInfo::Open(open)) => {
            if open.skip_confirmation
                || bot_hooks::confirm(
                    button,
                    &gettext("Open Link?"),
                    &gettext_f("Do you want to open {url}?", &[("url", &open.url)]),
                    &gettext("Open"),
                )
                .await
            {
                bot_hooks::open_url(button, &open.url);
            }
        }
        Ok(tdlib::enums::LoginUrlInfo::RequestConfirmation(confirmation)) => {
            let mut body = gettext_f(
                "{domain} wants to log you in with your Telegram account.",
                &[("domain", &confirmation.domain)],
            );
            let details: Vec<&str> = [
                confirmation.browser.as_str(),
                confirmation.platform.as_str(),
                confirmation.ip_address.as_str(),
                confirmation.location.as_str(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
            if !details.is_empty() {
                body.push_str("\n\n");
                body.push_str(&details.join(" · "));
            }

            let dialog = adw::AlertDialog::builder()
                .heading(gettext_f(
                    "Log in to {domain}?",
                    &[("domain", &confirmation.domain)],
                ))
                .body(body)
                .default_response("login")
                .close_response("cancel")
                .build();

            let write_access = confirmation.request_write_access.then(|| {
                let check = gtk::CheckButton::builder()
                    .label(gettext("Allow the bot to send me messages"))
                    .active(true)
                    .halign(gtk::Align::Center)
                    .build();
                dialog.set_extra_child(Some(&check));
                check
            });

            dialog.add_response("cancel", &gettext("Cancel"));
            dialog.add_response("login", &gettext("Log In"));
            dialog.set_response_appearance("login", adw::ResponseAppearance::Suggested);

            if dialog.choose_future(Some(button)).await != "login" {
                return;
            }

            let allow_write_access = write_access.is_some_and(|c| c.is_active());
            let result = {
                let _busy = BusyGuard::new(button);
                tdlib::functions::get_login_url(
                    chat_id,
                    message_id,
                    data.id,
                    allow_write_access,
                    client_id,
                )
                .await
            };

            match result {
                Ok(tdlib::enums::HttpUrl::HttpUrl(http_url)) => {
                    bot_hooks::open_url(button, &http_url.url);
                }
                Err(e) => {
                    log::warn!("Failed to get login URL: {e:?}");
                    utils::show_toast(
                        button,
                        gettext_f("Failed to log in: {error}", &[("error", &e.message)]),
                    );
                }
            }
        }
        Err(e) => {
            log::warn!("Failed to get login URL info: {e:?}");
            // Fall back to opening the plain URL.
            bot_hooks::open_url(button, &data.url);
        }
    }
}

async fn switch_inline(
    button: &gtk::Button,
    message: &model::Message,
    data: tdlib::types::InlineKeyboardButtonTypeSwitchInline,
) {
    let (Some(chat), Some(bot)) = (message.chat(), bot_user(message)) else {
        return;
    };
    let session = chat.session_();
    let username = bot.username();
    if username.is_empty() {
        utils::show_toast(button, gettext("This bot has no username"));
        return;
    }
    let text = inline_query_text(&username, &data.query);

    match data.target_chat {
        tdlib::enums::TargetChat::Current => {
            match bot_hooks::find_chat_action_bar(button, &session) {
                Some(bar) => bar.prefill_text(&text),
                None => utils::show_toast(button, gettext("Could not open the message entry")),
            }
        }
        tdlib::enums::TargetChat::Chosen(chosen) => {
            let filter = ChooseChatsFilter::for_target_chat_types(&chosen.types);
            let Some(target) =
                ChooseChatsDialog::choose(button, &session, &gettext("Choose a Chat"), filter)
                    .await
                    .and_then(|chats| chats.into_iter().next())
            else {
                return;
            };

            let Some(bar) = bot_hooks::find_chat_action_bar(button, &session) else {
                utils::show_toast(button, gettext("Could not open the message entry"));
                return;
            };

            if bar.chat().map(|c| c.id()) != Some(target.id())
                && !bot_hooks::select_chat_in_sidebar(button, &target)
            {
                utils::show_toast(button, gettext("Could not open the chat"));
                return;
            }

            // The chat switch might propagate asynchronously: wait until the
            // action bar shows the target chat before filling in the query.
            for _ in 0..20 {
                if bar.chat().map(|c| c.id()) == Some(target.id()) {
                    break;
                }
                glib::timeout_future(Duration::from_millis(50)).await;
            }
            if bar.chat().map(|c| c.id()) == Some(target.id()) {
                bar.prefill_text(&text);
            }
        }
        tdlib::enums::TargetChat::InternalLink(link) => {
            log::warn!("Unsupported switch-inline target: {link:?}");
            utils::show_toast(button, gettext("This button is not supported yet"));
        }
    }
}

async fn open_user(button: &gtk::Button, message: &model::Message, user_id: i64) {
    let Some(chat) = message.chat() else {
        return;
    };
    let session = chat.session_();
    let client_id = session.client_().id();

    let result = {
        let _busy = BusyGuard::new(button);
        tdlib::functions::create_private_chat(user_id, false, client_id).await
    };

    match result {
        Ok(tdlib::enums::Chat::Chat(td_chat)) => {
            if let Some(target) = session.try_chat(td_chat.id) {
                if !bot_hooks::select_chat_in_sidebar(button, &target) {
                    utils::show_toast(button, gettext("Could not open the chat"));
                }
            }
        }
        Err(e) => {
            log::warn!("Failed to open private chat with {user_id}: {e:?}");
            utils::show_toast(
                button,
                gettext_f("Failed to open chat: {error}", &[("error", &e.message)]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_rows_drops_empty_rows_and_keeps_order() {
        let rows = vec![vec![1, 2], vec![], vec![3], vec![], vec![4, 5, 6]];
        let visible = visible_rows(&rows);
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0], &[1, 2]);
        assert_eq!(visible[1], &[3]);
        assert_eq!(visible[2], &[4, 5, 6]);

        let empty: Vec<Vec<i32>> = vec![vec![], vec![]];
        assert!(visible_rows(&empty).is_empty());
    }

    #[test]
    fn corner_icons_only_for_non_callback_buttons() {
        use tdlib::enums::InlineKeyboardButtonType as T;

        assert!(
            corner_icon(&T::Url(tdlib::types::InlineKeyboardButtonTypeUrl {
                url: "https://example.com".into()
            }))
            .is_some()
        );
        assert!(corner_icon(&T::CopyText(
            tdlib::types::InlineKeyboardButtonTypeCopyText { text: "x".into() }
        ))
        .is_some());
        assert!(
            corner_icon(&T::WebApp(tdlib::types::InlineKeyboardButtonTypeWebApp {
                url: "https://example.com".into()
            }))
            .is_some()
        );
        assert!(corner_icon(&T::Callback(
            tdlib::types::InlineKeyboardButtonTypeCallback { data: "d".into() }
        ))
        .is_none());
        assert!(corner_icon(&T::CallbackGame).is_none());
        assert!(corner_icon(&T::Buy).is_none());
    }

    #[test]
    fn button_styles_map_to_css_classes() {
        use tdlib::enums::ButtonStyle;

        assert_eq!(style_class(&ButtonStyle::Default), None);
        assert_eq!(style_class(&ButtonStyle::Primary), Some("kb-primary"));
        assert_eq!(style_class(&ButtonStyle::Danger), Some("kb-danger"));
        assert_eq!(style_class(&ButtonStyle::Success), Some("kb-success"));
    }

    #[test]
    fn inline_query_text_prefixes_bot_username() {
        assert_eq!(inline_query_text("gif", "cats"), "@gif cats");
        assert_eq!(inline_query_text("gif", ""), "@gif ");
    }
}
