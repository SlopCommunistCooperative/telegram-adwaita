//! Development-only D-Bus UI automation bridge for headless end-to-end tests.
//!
//! Registers `auto-*` GActions on [`Application`] ONLY on the `Devel` profile.
//! `GApplication` exports actions on the session bus (`org.gtk.Actions`), so
//! `tests/e2e/run.py` can drive the real GTK 4 UI via `gdbus` against `fake-tdjson`.

use adw::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::application::Application;
use crate::config;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::types::ChatId;
use crate::ui;
use crate::utils;

pub(crate) fn output_dir() -> std::path::PathBuf {
    let dir = std::env::var_os("TELEGRAM_ADWAITA_AUTOMATION_DIR")
        .or_else(|| std::env::var_os("PAPER_PLANE_AUTOMATION_DIR"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            glib::user_cache_dir()
                .join("telegram-adwaita")
                .join("automation")
        });
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("automation: could not create {}: {e:?}", dir.display());
    }
    dir
}

fn is_artifact_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn write_artifact(name: &str, contents: &[u8]) {
    if !is_artifact_name(name) {
        log::warn!("automation: refusing to write artifact {name:?}");
        return;
    }
    let path = output_dir().join(name);
    let tmp = path.with_extension("part");
    match std::fs::write(&tmp, contents).and_then(|_| std::fs::rename(&tmp, &path)) {
        Ok(()) => log::info!("automation: wrote {}", path.display()),
        Err(e) => log::warn!("automation: failed to write {}: {e:?}", path.display()),
    }
}

fn descendant<T: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<T> {
    if let Some(found) = widget.downcast_ref::<T>() {
        return Some(found.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = descendant::<T>(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// `state.txt` label of a reaction type: the emoji, `[ce<id>]` for a custom emoji, `⭐` if paid.
fn reaction_label(reaction_type: &tdlib::enums::ReactionType) -> String {
    match reaction_type {
        tdlib::enums::ReactionType::Emoji(data) => data.emoji.clone(),
        tdlib::enums::ReactionType::CustomEmoji(data) => format!("[ce{}]", data.custom_emoji_id),
        tdlib::enums::ReactionType::Paid => "⭐".to_owned(),
    }
}

/// Parses a reaction label (see [`reaction_label`]). Paid reactions cost Telegram Stars
/// and are never sent, so `⭐` (like an empty or malformed label) yields `None`.
fn parse_reaction(label: &str) -> Option<tdlib::enums::ReactionType> {
    let label = label.trim();
    if label.is_empty() || label == "⭐" {
        return None;
    }
    if let Some(id) = label.strip_prefix("[ce").and_then(|r| r.strip_suffix(']')) {
        let custom_emoji_id = id.parse().ok()?;
        return Some(tdlib::enums::ReactionType::CustomEmoji(
            tdlib::types::ReactionTypeCustomEmoji { custom_emoji_id },
        ));
    }
    Some(tdlib::enums::ReactionType::Emoji(
        tdlib::types::ReactionTypeEmoji {
            emoji: label.to_owned(),
        },
    ))
}

/// `👍2,[ce137]3*,⭐10`: label and count of each `(type, count, chosen)` reaction,
/// with `*` when the user chose it.
fn format_reactions<'a>(
    reactions: impl IntoIterator<Item = (&'a tdlib::enums::ReactionType, i32, bool)>,
) -> String {
    reactions
        .into_iter()
        .map(|(reaction_type, count, chosen)| {
            let star = if chosen { "*" } else { "" };
            format!("{}{count}{star}", reaction_label(reaction_type))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn tsv_field(text: &str) -> String {
    text.replace(['\t', '\n'], " ")
}

impl Application {
    /// Registers development-only automation actions. No-op on release builds.
    pub(crate) fn setup_automation(&self) {
        if config::PROFILE != "Devel" {
            return;
        }

        log::info!(
            "Automation bridge enabled; artifacts dir: {}",
            output_dir().display()
        );

        let string = Some(glib::VariantTy::STRING);
        let int64 = Some(glib::VariantTy::INT64);
        let tuple = |s: &'static str| glib::VariantTy::new(s).ok();

        self.add_auto_action("auto-screenshot", string, |app, p| {
            let name = p
                .and_then(|p| p.get::<String>())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "screenshot".to_owned());
            app.auto_screenshot(&name);
        });
        self.add_auto_action("auto-state", None, |app, _| app.auto_state());
        self.add_auto_action("auto-list-chats", None, |app, _| app.auto_list_chats());
        self.add_auto_action("auto-open-chat", int64, |app, p| {
            if let Some(chat_id) = p.and_then(|p| p.get::<i64>()) {
                app.auto_open_chat(chat_id);
            }
        });
        self.add_auto_action("auto-send-text", string, |app, p| {
            if let Some(text) = p.and_then(|p| p.get::<String>()) {
                app.auto_send_text(&text);
            }
        });
        self.add_auto_action("auto-set-boolean", tuple("(sb)"), |_, p| {
            if let Some((key, value)) = p.and_then(|p| p.get::<(String, bool)>()) {
                let settings = gio::Settings::new(config::APP_ID);
                if let Err(e) = settings.set_boolean(&key, value) {
                    log::warn!("auto-set-boolean({key}): {e}");
                }
            }
        });
        self.add_auto_action("auto-set-string", tuple("(ss)"), |_, p| {
            if let Some((key, value)) = p.and_then(|p| p.get::<(String, String)>()) {
                let settings = gio::Settings::new(config::APP_ID);
                if let Err(e) = settings.set_string(&key, &value) {
                    log::warn!("auto-set-string({key}): {e}");
                }
            }
        });
        self.add_auto_action("auto-close-window", None, |app, _| {
            if let Some(window) = app.maybe_main_window() {
                window.close();
            }
        });
        self.add_auto_action("auto-window-size", tuple("(ii)"), |app, p| {
            if let (Some((width, height)), Some(window)) = (
                p.and_then(|p| p.get::<(i32, i32)>()),
                app.maybe_main_window(),
            ) {
                window.set_default_size(width, height);
            }
        });
        self.add_auto_action("auto-submit-phone", string, |app, p| {
            if let Some(phone) = p.and_then(|p| p.get::<String>()) {
                app.auto_submit_phone(phone);
            }
        });
        self.add_auto_action("auto-submit-code", string, |app, p| {
            if let Some(code) = p.and_then(|p| p.get::<String>()) {
                app.auto_submit_code(code);
            }
        });
        self.add_auto_action("auto-submit-registration", tuple("(ss)"), |app, p| {
            if let Some((first, last)) = p.and_then(|p| p.get::<(String, String)>()) {
                app.auto_submit_registration(first, last);
            }
        });
        self.add_auto_action("auto-search", string, |app, p| {
            if let Some(query) = p.and_then(|p| p.get::<String>()) {
                app.auto_search(&query);
            }
        });
        self.add_auto_action("auto-scroll", Some(glib::VariantTy::DOUBLE), |app, p| {
            if let Some(fraction) = p.and_then(|p| p.get::<f64>()) {
                app.auto_scroll(fraction);
            }
        });
        self.add_auto_action("auto-history-action", tuple("(sx)"), |app, p| {
            if let Some((action, id)) = p.and_then(|p| p.get::<(String, i64)>()) {
                app.auto_history_action(&action, id);
            }
        });
        self.add_auto_action("auto-react", tuple("(xs)"), |app, p| {
            if let Some((message_id, label)) = p.and_then(|p| p.get::<(i64, String)>()) {
                app.auto_react(message_id, &label);
            }
        });
        self.add_auto_action("auto-fetch-properties", int64, |app, p| {
            if let Some(message) = p
                .and_then(|p| p.get::<i64>())
                .and_then(|id| app.open_chat_message(id))
            {
                utils::spawn(async move { message.fetch_properties().await });
            }
        });
        self.add_auto_action("auto-copy-selected", None, |app, _| {
            app.auto_copy_selected()
        });
        self.add_auto_action("auto-delete-options", None, |app, _| {
            app.auto_delete_options()
        });
        self.add_auto_action(
            "auto-delete-selected",
            Some(glib::VariantTy::BOOLEAN),
            |app, p| {
                if let Some(revoke) = p.and_then(|p| p.get::<bool>()) {
                    app.auto_delete_selected(revoke);
                }
            },
        );
        self.add_auto_action("auto-forward-selected", int64, |app, p| {
            if let Some(target_chat_id) = p.and_then(|p| p.get::<i64>()) {
                app.auto_forward_selected(target_chat_id);
            }
        });
    }

    fn add_auto_action(
        &self,
        name: &str,
        parameter_type: Option<&glib::VariantTy>,
        handler: impl Fn(&Application, Option<&glib::Variant>) + 'static,
    ) {
        let action = gio::SimpleAction::new(name, parameter_type);
        action.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, parameter| handler(&app, parameter)
        ));
        self.add_action(&action);
    }

    /// The account shown in the window (the first one before the window has picked one).
    fn active_client(&self) -> Option<model::Client> {
        let window = self.maybe_main_window()?;
        let view = window.client_manager_view();
        view.active_client().or_else(|| {
            view.client_manager()
                .item(0)
                .and_downcast::<model::Client>()
        })
    }

    fn active_session(&self) -> Option<model::ClientStateSession> {
        self.active_client()?
            .state()
            .and_downcast::<model::ClientStateSession>()
    }

    /// The `ui::Session` of the active account.
    fn session_view(&self) -> Option<ui::Session> {
        self.maybe_main_window()?
            .client_manager_view()
            .active_session()
    }

    /// The history of the open chat.
    fn chat_history(&self) -> Option<ui::ChatHistory> {
        descendant::<ui::ChatHistory>(self.session_view()?.upcast_ref())
    }

    fn history_list_view(history: &ui::ChatHistory) -> Option<gtk::ListView> {
        descendant::<gtk::ListView>(history.upcast_ref())
    }

    /// The loaded message `id` of the open chat.
    fn open_chat_message(&self, id: i64) -> Option<model::Message> {
        self.chat_history()?.chat()?.message(id)
    }

    /// The open chat and the ids of its selected messages, if any are selected.
    fn selection(&self) -> Option<(ui::ChatHistory, model::Chat, Vec<i64>)> {
        let history = self.chat_history()?;
        let chat = history.chat()?;
        let ids = history.selected_message_ids_sorted();
        (!ids.is_empty()).then_some((history, chat, ids))
    }

    fn auto_screenshot(&self, name: &str) {
        let Some(window) = self.maybe_main_window() else {
            return;
        };
        let Some(renderer) = window.renderer() else {
            log::warn!("auto-screenshot: window is not realized");
            return;
        };
        let paintable = gtk::WidgetPaintable::new(Some(&window));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
        let Some(node) = snapshot.to_node() else {
            return;
        };
        let texture = renderer.render_texture(&node, None);
        write_artifact(&format!("{name}.png"), &texture.save_to_png_bytes());
    }

    fn auto_list_chats(&self) {
        let mut out = String::new();
        if let Some(session) = self.active_session() {
            let list = session.main_chat_list();
            for i in 0..list.n_items() {
                if let Some(item) = list.item(i).and_downcast::<model::ChatListItem>() {
                    let chat = item.chat_();
                    let title = tsv_field(&chat.title());
                    out.push_str(&format!(
                        "{}\t{}\t{}\n",
                        chat.id(),
                        title,
                        chat.unread_count()
                    ));
                }
            }
        }
        write_artifact("chats.txt", out.as_bytes());
    }

    fn auto_open_chat(&self, chat_id: ChatId) {
        let (Some(window), Some(client)) = (self.maybe_main_window(), self.active_client()) else {
            return;
        };
        window.select_chat(client.id(), chat_id);
    }

    fn auto_send_text(&self, text: &str) {
        let Some(session) = self.session_view() else {
            return;
        };
        if let Some(bar) = descendant::<ui::ChatActionBar>(session.upcast_ref()) {
            bar.prefill_text(text);
            let _ = bar.activate_action("chat-action-bar.send-text-message", None);
        }
    }

    fn auth_state(&self) -> Option<glib::Object> {
        self.active_client()?
            .state()
            .and_downcast::<model::ClientStateAuth>()?
            .state()
    }

    fn auto_submit_phone(&self, phone: String) {
        if let Some(state) = self
            .auth_state()
            .and_downcast::<model::ClientStateAuthPhoneNumber>()
        {
            utils::spawn(async move {
                let _ = state.send_phone_number(&phone).await;
            });
        }
    }

    fn auto_submit_code(&self, code: String) {
        if let Some(state) = self
            .auth_state()
            .and_downcast::<model::ClientStateAuthCode>()
        {
            utils::spawn(async move {
                if let Err(e) = state.send_code(code).await {
                    log::warn!("auto-submit-code failed: {e:?}");
                }
            });
        }
    }

    fn auto_submit_registration(&self, first_name: String, last_name: String) {
        if let Some(state) = self
            .auth_state()
            .and_downcast::<model::ClientStateAuthRegistration>()
        {
            utils::spawn(async move {
                if let Err(e) = state.send_registration(first_name, last_name).await {
                    log::warn!("auto-submit-registration failed: {e:?}");
                }
            });
        }
    }

    fn auto_search(&self, query: &str) {
        let Some(session) = self.session_view() else {
            return;
        };
        session.begin_chats_search();
        if let Some(search) = descendant::<ui::SidebarSearch>(session.upcast_ref()) {
            search.set_query(query);
        }
    }

    /// Scrolls the history to `fraction` of its scrollable range (0 = top, 1 = bottom).
    fn auto_scroll(&self, fraction: f64) {
        let adjustment = self
            .chat_history()
            .as_ref()
            .and_then(Self::history_list_view)
            .and_then(|list_view| list_view.vadjustment());
        if let Some(adj) = adjustment {
            let range = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value(adj.lower() + range * fraction.clamp(0.0, 1.0));
        }
    }

    /// Does what the history's buttons and menus do, for the message `id` if needed.
    fn auto_history_action(&self, action: &str, id: i64) {
        let Some(history) = self.chat_history() else {
            return;
        };
        let activate = |name: &str, target: Option<&glib::Variant>| {
            if let Err(e) = history.activate_action(name, target) {
                log::warn!("auto-history-action {name}: {e}");
            }
        };
        match action {
            "scroll-down" | "scroll-to-mention" | "view-info" => {
                activate(&format!("chat-history.{action}"), None)
            }
            "reply" => activate("chat-history.reply", Some(&id.to_variant())),
            "jump-to-message" => history.jump_to_message(id),
            "toggle-selection" => history.toggle_message_selection(id),
            "cancel-selection" => history.clear_selection(),
            "reply-selected" => {
                if let [message_id] = history.selected_message_ids_sorted()[..] {
                    history.clear_selection();
                    activate("chat-history.reply", Some(&message_id.to_variant()));
                }
            }
            other => log::warn!("auto-history-action: unknown action {other:?}"),
        }
    }

    /// Toggles a reaction on a message of the open chat, like a click on its chip.
    fn auto_react(&self, message_id: i64, label: &str) {
        let (Some(message), Some(reaction_type)) =
            (self.open_chat_message(message_id), parse_reaction(label))
        else {
            return;
        };
        let Some(chat) = message.chat() else {
            return;
        };
        let chosen = message
            .interaction_info()
            .reactions()
            .iter()
            .any(|r| r.is_chosen && reaction_label(&r.reaction_type) == label.trim());
        let Some(session) = chat.session() else {
            return;
        };
        let client_id = session.client_id();
        if client_id == 0 || session.client().is_none() {
            return;
        }
        let chat_id = chat.id();
        utils::spawn(async move {
            let result = if chosen {
                tdlib::functions::remove_message_reaction(
                    chat_id,
                    message_id,
                    reaction_type,
                    client_id,
                )
                .await
            } else {
                tdlib::functions::add_message_reaction(
                    chat_id,
                    message_id,
                    reaction_type,
                    false,
                    true,
                    client_id,
                )
                .await
            };
            if let Err(e) = result {
                log::warn!("auto-react failed: {e:?}");
            }
        });
    }

    /// Copies the selection like its button does and writes the clipboard to `copied.txt`.
    fn auto_copy_selected(&self) {
        let Some(history) = self.chat_history() else {
            return;
        };
        if let Err(e) = history.activate_action("chat-history.copy-selected", None) {
            log::warn!("auto-copy-selected: {e}");
            return;
        }
        let clipboard = history.clipboard();
        utils::spawn(async move {
            match clipboard.read_text_future().await {
                Ok(text) => write_artifact("copied.txt", text.unwrap_or_default().as_bytes()),
                Err(e) => log::warn!("auto-copy-selected: reading the clipboard failed: {e}"),
            }
        });
    }

    /// Writes to `delete-options.txt` whether the selection can be deleted for the user
    /// only (`me`) and for everyone (`everyone`), as the delete dialog offers.
    fn auto_delete_options(&self) {
        let Some((_, chat, ids)) = self.selection() else {
            return;
        };
        let messages: Vec<model::Message> = ids.iter().filter_map(|id| chat.message(*id)).collect();
        utils::spawn(async move {
            for message in &messages {
                message.fetch_properties().await;
            }
            let all = |allowed: fn(&model::Message) -> bool| {
                !messages.is_empty() && messages.iter().all(allowed)
            };
            let me = all(model::Message::can_be_deleted_only_for_self_cached);
            let everyone = all(model::Message::can_be_deleted_for_all_users_cached);
            write_artifact(
                "delete-options.txt",
                format!("me\t{me}\neveryone\t{everyone}\n").as_bytes(),
            );
        });
    }

    fn auto_delete_selected(&self, revoke: bool) {
        let Some((history, chat, ids)) = self.selection() else {
            return;
        };
        history.clear_selection();
        utils::spawn(async move {
            if let Err(e) = chat.delete_messages(ids, revoke).await {
                log::warn!("auto-delete-selected failed: {e:?}");
            }
        });
    }

    fn auto_forward_selected(&self, target_chat_id: ChatId) {
        let Some((history, chat, ids)) = self.selection() else {
            return;
        };
        history.clear_selection();
        let Some(session) = chat.session() else {
            return;
        };
        let client_id = session.client_id();
        if client_id == 0 || session.client().is_none() {
            return;
        }
        let from_chat_id = chat.id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::forward_messages(
                target_chat_id,
                None,
                from_chat_id,
                ids,
                None,
                false,
                false,
                client_id,
            )
            .await
            {
                log::warn!("auto-forward-selected failed: {e:?}");
            }
        });
    }

    fn auto_state(&self) {
        let mut out = String::new();
        if let Some(client) = self.active_client() {
            let state_name = client
                .state()
                .map(|s| s.type_().name().to_owned())
                .unwrap_or_else(|| "None".to_owned());
            out.push_str(&format!("client-state\t{state_name}\n"));
            if let Some(auth) = client.state().and_downcast::<model::ClientStateAuth>() {
                let auth_name = auth
                    .state()
                    .map(|s| s.type_().name().to_owned())
                    .unwrap_or_else(|| "None".to_owned());
                out.push_str(&format!("auth-state\t{auth_name}\n"));
            }
        } else {
            out.push_str("client-state\tNone\n");
        }

        let window_visible = self.maybe_main_window().is_some_and(|w| w.is_visible());
        out.push_str(&format!("window\t{window_visible}\n"));

        if let Some(history) = self.chat_history() {
            write_history_state(&history, &mut out);
        }
        if let Some(results) = self
            .session_view()
            .and_then(|session| descendant::<ui::SidebarSearch>(session.upcast_ref()))
            .filter(|search| search.is_mapped())
            .and_then(|search| search.results())
        {
            write_search_state(&results, &mut out);
        }

        write_artifact("state.txt", out.as_bytes());
    }
}

/// The `open-chat`, `selection*`, `bottom-bar`, `scroll` and per-message lines of `state.txt`.
fn write_history_state(history: &ui::ChatHistory, out: &mut String) {
    let chat = history.chat();
    if let Some(chat) = &chat {
        out.push_str(&format!(
            "open-chat\t{}\t{}\n",
            chat.id(),
            tsv_field(&chat.title())
        ));
    }

    let selected = history.selected_message_ids_sorted();
    let ids: Vec<String> = selected.iter().map(i64::to_string).collect();
    let selecting = history.is_selection_mode();
    out.push_str(&format!("selection\t{selecting}\t{}\n", ids.join(",")));
    if !selected.is_empty() {
        let count = selected.len().to_string();
        let n = u32::try_from(selected.len()).unwrap_or(u32::MAX);
        let title = ngettext_f(
            "{count} selected",
            "{count} selected",
            n,
            &[("count", &count)],
        );
        out.push_str(&format!("selection-title\t{title}\n"));
    }
    let bottom_bar = if selecting { "selection" } else { "composer" };
    out.push_str(&format!("bottom-bar\t{bottom_bar}\n"));

    let Some(list_view) = Application::history_list_view(history) else {
        return;
    };
    if let Some(adj) = list_view.vadjustment() {
        let (value, page, upper) = (adj.value(), adj.page_size(), adj.upper());
        out.push_str(&format!("scroll\t{value}\t{page}\t{upper}\n"));
    }
    let Some(items) = list_view.model() else {
        return;
    };
    let mut deleted_rows = 0;
    for i in (0..items.n_items()).rev() {
        let Some(item) = items.item(i).and_downcast::<model::ChatHistoryItem>() else {
            continue;
        };
        let Some(message) = item.message() else {
            continue;
        };
        let id = message.id();
        let text = tsv_field(&strings::message_content(message));
        out.push_str(&format!("message\t{id}\t{text}\n"));
        let deleted = if message.is_deleted() { "deleted" } else { "-" };
        let edited = if message.is_edited() { "edited" } else { "-" };
        out.push_str(&format!("archive\t{id}\t{deleted}\t{edited}\n"));
        if message.is_deleted() {
            deleted_rows += 1;
        }
        out.push_str(&format!(
            "can-edit\t{id}\t{}\n",
            message.can_be_edited_cached()
        ));

        let reactions = message.interaction_info().reactions();
        if !reactions.is_empty() {
            let formatted = format_reactions(
                reactions
                    .iter()
                    .map(|r| (&r.reaction_type, r.total_count, r.is_chosen)),
            );
            out.push_str(&format!("reactions\t{id}\t{formatted}\n"));
        }
        if let Some(replied) = replied_message(chat.as_ref(), message) {
            let text = tsv_field(&strings::message_content(&replied));
            out.push_str(&format!("reply\t{text}\n"));
        }
    }
    out.push_str(&format!("deleted-rows\t{deleted_rows}\n"));
}

/// The loaded message of `chat` that `message` replies to.
fn replied_message(chat: Option<&model::Chat>, message: &model::Message) -> Option<model::Message> {
    let chat = chat?;
    match message.reply_to()?.0 {
        tdlib::enums::MessageReplyTo::Message(data)
            if data.chat_id == chat.id() || data.chat_id == 0 =>
        {
            chat.message(data.message_id)
        }
        _ => None,
    }
}

/// The `search` lines of `state.txt`: `#<Section>` headers, chat titles and user names.
fn write_search_state(results: &gio::ListModel, out: &mut String) {
    for i in 0..results.n_items() {
        let Some(item) = results.item(i) else {
            continue;
        };
        let label = if let Some(section) = item.downcast_ref::<ui::SidebarSearchSection>() {
            match section.section_type() {
                ui::SidebarSearchSectionType::Chats => "#Chats".to_owned(),
                ui::SidebarSearchSectionType::Global => "#Global".to_owned(),
                ui::SidebarSearchSectionType::Recent => "#Recent".to_owned(),
            }
        } else if let Some(chat) = item.downcast_ref::<model::Chat>() {
            chat.title()
        } else if let Some(user) = item.downcast_ref::<model::User>() {
            format!("{} {}", user.first_name(), user.last_name())
                .trim()
                .to_owned()
        } else {
            continue;
        };
        out.push_str(&format!("search\t{}\n", tsv_field(&label)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_names_reject_path_traversal() {
        assert!(is_artifact_name("state.txt"));
        assert!(is_artifact_name("shot-01_a.png"));
        assert!(!is_artifact_name(""));
        assert!(!is_artifact_name(".hidden"));
        assert!(!is_artifact_name("../escape.txt"));
        assert!(!is_artifact_name("sub/dir.png"));
    }

    #[test]
    fn reaction_labels_round_trip() {
        for label in ["👍", "[ce137]"] {
            let parsed = parse_reaction(label).expect("a sendable reaction");
            assert_eq!(reaction_label(&parsed), label);
        }
        assert!(
            parse_reaction("⭐").is_none(),
            "paid reactions are never sent"
        );
        assert!(parse_reaction("  ").is_none());
        assert!(parse_reaction("[ceNaN]").is_none());
    }

    #[test]
    fn reactions_are_formatted_like_the_e2e_expects() {
        let thumbs = parse_reaction("👍").unwrap();
        let custom = parse_reaction("[ce137]").unwrap();
        let paid = tdlib::enums::ReactionType::Paid;
        let formatted =
            format_reactions([(&thumbs, 3, true), (&custom, 3, false), (&paid, 10, false)]);
        assert_eq!(formatted, "👍3*,[ce137]3,⭐10");
        assert_eq!(format_reactions([]), "");
        assert_eq!(tsv_field("a\tb\nc"), "a b c");
    }
}
