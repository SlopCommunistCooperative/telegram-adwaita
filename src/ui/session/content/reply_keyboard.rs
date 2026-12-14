//! Reply keyboards (`ReplyMarkup::ShowKeyboard`): the collapsible panel shown below the
//! `ChatActionBar` and the handlers for every `KeyboardButtonType`.

use std::cell::Cell;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;

use super::bot_hooks;
use super::choose_chats_dialog::ChooseChatsDialog;
use super::choose_chats_dialog::ChooseChatsFilter;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

const MAX_POLL_OPTIONS: usize = 10;
const MAX_POLL_QUESTION_CHARS: usize = 255;
const MAX_POLL_OPTION_CHARS: usize = 100;

type PressCallback = Rc<dyn Fn(&tdlib::types::KeyboardButton)>;

/// Returns the non-empty rows of a reply keyboard, preserving their order.
pub(crate) fn visible_rows<T>(rows: &[Vec<T>]) -> Vec<&[T]> {
    rows.iter()
        .filter(|row| !row.is_empty())
        .map(|row| row.as_slice())
        .collect()
}

/// The panel that shows the buttons of a reply keyboard.
#[derive(Clone)]
pub(crate) struct ReplyKeyboardPanel {
    revealer: gtk::Revealer,
    rows_box: gtk::Box,
    one_time: Rc<Cell<bool>>,
    on_press: Rc<RefCell<Option<PressCallback>>>,
}

impl fmt::Debug for ReplyKeyboardPanel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReplyKeyboardPanel")
            .field("revealed", &self.revealer.reveals_child())
            .finish()
    }
}

impl Default for ReplyKeyboardPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplyKeyboardPanel {
    pub(crate) fn new() -> Self {
        let rows_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .margin_bottom(6)
            .build();

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(240)
            .child(&rows_box)
            .build();

        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .reveal_child(false)
            .child(&scrolled)
            .build();

        Self {
            revealer,
            rows_box,
            one_time: Rc::default(),
            on_press: Rc::default(),
        }
    }

    /// The root widget of the panel, to be placed below the message entry.
    pub(crate) fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    /// Whether the keyboard asked to be hidden after the first button press.
    pub(crate) fn one_time(&self) -> bool {
        self.one_time.get()
    }

    pub(crate) fn set_revealed(&self, revealed: bool) {
        self.revealer.set_reveal_child(revealed);
    }

    /// Sets the callback invoked when a button is pressed.
    pub(crate) fn connect_pressed(
        &self,
        callback: impl Fn(&tdlib::types::KeyboardButton) + 'static,
    ) {
        self.on_press.replace(Some(Rc::new(callback)));
    }

    pub(crate) fn clear(&self) {
        while let Some(child) = self.rows_box.first_child() {
            self.rows_box.remove(&child);
        }
        self.one_time.set(false);
    }

    /// Replaces the buttons with the ones of `keyboard`.
    pub(crate) fn populate(&self, keyboard: &tdlib::types::ReplyMarkupShowKeyboard) {
        self.clear();
        self.one_time.set(keyboard.one_time);

        for row in visible_rows(&keyboard.rows) {
            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .homogeneous(true)
                .build();

            for data in row {
                row_box.append(&self.build_button(data, keyboard.resize_keyboard));
            }
            self.rows_box.append(&row_box);
        }
    }

    fn build_button(&self, data: &tdlib::types::KeyboardButton, resize: bool) -> gtk::Button {
        let button = gtk::Button::builder()
            .hexpand(true)
            .tooltip_text(data.text.as_str())
            .child(
                &gtk::Label::builder()
                    .label(data.text.as_str())
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .max_width_chars(30)
                    .build(),
            )
            .build();

        if !resize {
            button.set_height_request(42);
        }

        match data.style {
            tdlib::enums::ButtonStyle::Primary => button.add_css_class("suggested-action"),
            tdlib::enums::ButtonStyle::Danger => button.add_css_class("destructive-action"),
            tdlib::enums::ButtonStyle::Success => button.add_css_class("success"),
            tdlib::enums::ButtonStyle::Default => {}
        }

        let on_press = self.on_press.clone();
        let data = data.clone();
        button.connect_clicked(move |_| {
            let callback = on_press.borrow().clone();
            if let Some(callback) = callback {
                callback(&data);
            }
        });

        button
    }
}

/// Handles a press on a reply keyboard button.
///
/// `message_id` is the id of the message that carries the keyboard
/// (`Chat::reply_markup_message_id`).
pub(crate) async fn handle_keyboard_button(
    bar: &ui::ChatActionBar,
    message_id: i64,
    button: tdlib::types::KeyboardButton,
) {
    use tdlib::enums::KeyboardButtonType as T;

    let Some(chat) = bar.chat() else {
        return;
    };
    let session = chat.session_();
    let client_id = session.client_().id();

    match button.r#type {
        T::Text => {
            if let Err(e) = bar.send_plain_text(button.text).await {
                log::warn!("Failed to send keyboard button text: {e:?}");
                utils::show_toast(bar, gettext("Failed to send message"));
            }
        }
        T::RequestPhoneNumber => {
            let confirmed = bot_hooks::confirm(
                bar,
                &gettext("Share Phone Number?"),
                &gettext("The bot will receive your phone number and name."),
                &gettext("Share"),
            )
            .await;
            if !confirmed {
                return;
            }

            let me = session.me_();
            let content = tdlib::enums::InputMessageContent::InputMessageContact(
                tdlib::types::InputMessageContact {
                    contact: tdlib::types::Contact {
                        phone_number: me.phone_number(),
                        first_name: me.first_name(),
                        last_name: me.last_name(),
                        vcard: String::new(),
                        user_id: me.id(),
                    },
                },
            );
            if let Err(e) = bar.send_content(content).await {
                log::warn!("Failed to share phone number: {e:?}");
                utils::show_toast(bar, gettext("Failed to share phone number"));
            }
        }
        T::RequestLocation => {
            bot_hooks::show_info(
                bar,
                Some(&gettext("Location Unavailable")),
                &gettext(
                    "Sharing your location is not supported on this device. You can type your answer manually instead.",
                ),
            );
        }
        T::RequestPoll(request) => {
            let Some(poll) = ask_poll(bar, &request).await else {
                return;
            };
            let content = tdlib::enums::InputMessageContent::InputMessagePoll(poll);
            if let Err(e) = bar.send_content(content).await {
                log::warn!("Failed to send poll: {e:?}");
                utils::show_toast(
                    bar,
                    gettext_f("Failed to send poll: {error}", &[("error", &e.message)]),
                );
            }
        }
        T::RequestUsers(request) => {
            let filter = ChooseChatsFilter::for_request_users(&request);
            let Some(user_ids) =
                ChooseChatsDialog::choose_ids(bar, &session, &gettext("Share with Bot"), filter)
                    .await
            else {
                return;
            };

            if let Err(e) = tdlib::functions::share_users_with_bot(
                chat.id(),
                message_id,
                request.id,
                user_ids,
                false,
                client_id,
            )
            .await
            {
                log::warn!("Failed to share users with bot: {e:?}");
                utils::show_toast(
                    bar,
                    gettext_f("Failed to share: {error}", &[("error", &e.message)]),
                );
            }
        }
        T::RequestChat(request) => {
            let filter = ChooseChatsFilter::for_request_chat(&request);
            let Some(shared) =
                ChooseChatsDialog::choose_ids(bar, &session, &gettext("Share with Bot"), filter)
                    .await
                    .and_then(|ids| ids.into_iter().next())
            else {
                return;
            };

            // Let TDLib verify the chat against the request (admin rights, forum, ...)
            // before actually sharing it.
            for only_check in [true, false] {
                if let Err(e) = tdlib::functions::share_chat_with_bot(
                    chat.id(),
                    message_id,
                    request.id,
                    shared,
                    only_check,
                    client_id,
                )
                .await
                {
                    log::warn!("Failed to share chat with bot (only_check={only_check}): {e:?}");
                    utils::show_toast(
                        bar,
                        gettext_f("Failed to share: {error}", &[("error", &e.message)]),
                    );
                    return;
                }
            }
        }
        T::WebApp(data) => {
            let bot_user_id = match chat.chat_type() {
                model::ChatType::Private(user) => user.id(),
                _ => {
                    bot_hooks::open_url_externally(bar, &data.url);
                    return;
                }
            };

            bot_hooks::open_web_app(
                bar,
                bot_hooks::BotWebAppRequest {
                    chat,
                    bot_user_id,
                    url: data.url,
                    button_text: button.text,
                    source: bot_hooks::BotWebAppSource::KeyboardButton,
                },
            );
        }
    }
}

/// Splits the text of the poll options editor into normalized options:
/// one per line, trimmed, without empty lines, limited in length and count.
pub(crate) fn normalize_poll_options(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.chars().take(MAX_POLL_OPTION_CHARS).collect::<String>())
        .take(MAX_POLL_OPTIONS)
        .collect()
}

/// A poll can be sent if it has a question and at least two options.
pub(crate) fn is_poll_valid(question: &str, options: &[String]) -> bool {
    !question.trim().is_empty() && options.len() >= 2
}

fn plain_text(text: String) -> tdlib::types::FormattedText {
    tdlib::types::FormattedText {
        text,
        entities: vec![],
    }
}

/// Shows a quick poll creation dialog. Resolves to `None` if it was cancelled.
async fn ask_poll(
    widget: &impl IsA<gtk::Widget>,
    request: &tdlib::types::KeyboardButtonTypeRequestPoll,
) -> Option<tdlib::types::InputMessagePoll> {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .width_request(320)
        .build();

    let question_entry = gtk::Entry::builder()
        .placeholder_text(gettext("Question"))
        .max_length(MAX_POLL_QUESTION_CHARS as i32)
        .activates_default(false)
        .build();
    content.append(&question_entry);

    content.append(
        &gtk::Label::builder()
            .label(gettext_f(
                "Options, one per line (2 to {max})",
                &[("max", &MAX_POLL_OPTIONS.to_string())],
            ))
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build(),
    );

    let options_view = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(6)
        .bottom_margin(6)
        .left_margin(8)
        .right_margin(8)
        .build();
    content.append(
        &gtk::ScrolledWindow::builder()
            .min_content_height(110)
            .max_content_height(160)
            .css_classes(["card"])
            .child(&options_view)
            .build(),
    );

    let anonymous_check = gtk::CheckButton::builder()
        .label(gettext("Anonymous voting"))
        .active(true)
        .build();
    content.append(&anonymous_check);

    let multiple_check = gtk::CheckButton::builder()
        .label(gettext("Allow multiple answers"))
        .build();
    content.append(&multiple_check);

    let quiz_check = gtk::CheckButton::builder()
        .label(gettext("Quiz mode"))
        .build();
    content.append(&quiz_check);

    let correct_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .visible(false)
        .build();
    correct_box.append(
        &gtk::Label::builder()
            .label(gettext("Correct option number"))
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    let correct_spin = gtk::SpinButton::with_range(1.0, MAX_POLL_OPTIONS as f64, 1.0);
    correct_box.append(&correct_spin);
    content.append(&correct_box);

    // Which poll kinds are allowed by the bot.
    let is_quiz_initially = request.force_quiz;
    quiz_check.set_active(is_quiz_initially);
    quiz_check.set_visible(!request.force_quiz && !request.force_regular);
    multiple_check.set_visible(!request.force_quiz);
    correct_box.set_visible(is_quiz_initially);

    quiz_check.connect_toggled({
        let multiple_check = multiple_check.clone();
        let correct_box = correct_box.clone();
        move |check| {
            multiple_check.set_visible(!check.is_active());
            correct_box.set_visible(check.is_active());
        }
    });

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("New Poll"))
        .default_response("send")
        .close_response("cancel")
        .extra_child(&content)
        .build();
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("send", &gettext("Send"));
    dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("send", false);

    let options_text = |view: &gtk::TextView| -> String {
        let buffer = view.buffer();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string()
    };

    // Only weak references are captured, so the dialog and its widgets can be freed.
    let update_valid = {
        let dialog = dialog.downgrade();
        let question_entry = question_entry.downgrade();
        let options_view = options_view.downgrade();
        Rc::new(move || {
            let (Some(dialog), Some(question_entry), Some(options_view)) = (
                dialog.upgrade(),
                question_entry.upgrade(),
                options_view.upgrade(),
            ) else {
                return;
            };
            let options = normalize_poll_options(&options_text(&options_view));
            dialog.set_response_enabled("send", is_poll_valid(&question_entry.text(), &options));
        })
    };
    question_entry.connect_changed({
        let update_valid = update_valid.clone();
        move |_| update_valid()
    });
    options_view.buffer().connect_changed({
        let update_valid = update_valid.clone();
        move |_| update_valid()
    });

    if dialog.choose_future(Some(widget)).await != "send" {
        return None;
    }

    let options = normalize_poll_options(&options_text(&options_view));
    let question: String = question_entry
        .text()
        .trim()
        .chars()
        .take(MAX_POLL_QUESTION_CHARS)
        .collect();
    if !is_poll_valid(&question, &options) {
        return None;
    }

    let poll_type = if quiz_check.is_active() {
        let correct = (correct_spin.value_as_int().max(1) as usize).min(options.len()) - 1;
        tdlib::enums::PollType::Quiz(tdlib::types::PollTypeQuiz {
            correct_option_id: correct as i32,
            explanation: plain_text(String::new()),
        })
    } else {
        tdlib::enums::PollType::Regular(tdlib::types::PollTypeRegular {
            allow_multiple_answers: multiple_check.is_active(),
        })
    };

    Some(tdlib::types::InputMessagePoll {
        question: plain_text(question),
        options: options.into_iter().map(plain_text).collect(),
        is_anonymous: anonymous_check.is_active(),
        r#type: poll_type,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_rows_skip_empty_rows() {
        let rows = vec![vec!["a", "b"], vec![], vec!["c"]];
        let visible = visible_rows(&rows);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0], &["a", "b"]);
        assert_eq!(visible[1], &["c"]);
    }

    #[test]
    fn poll_options_are_trimmed_and_limited() {
        assert_eq!(
            normalize_poll_options("  Yes \n\n No\n   \nMaybe"),
            ["Yes", "No", "Maybe"]
        );
        assert!(normalize_poll_options("   \n\n").is_empty());

        let many = (0..20)
            .map(|i| format!("opt{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(normalize_poll_options(&many).len(), MAX_POLL_OPTIONS);

        let long = "x".repeat(300);
        assert_eq!(
            normalize_poll_options(&long)[0].chars().count(),
            MAX_POLL_OPTION_CHARS
        );
    }

    #[test]
    fn poll_needs_question_and_two_options() {
        let two = vec!["a".to_string(), "b".to_string()];
        assert!(is_poll_valid("Question?", &two));
        assert!(!is_poll_valid("   ", &two));
        assert!(!is_poll_valid("Question?", &two[..1]));
        assert!(!is_poll_valid("Question?", &[]));
    }
}
