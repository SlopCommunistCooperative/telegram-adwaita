use std::rc::Rc;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::super::bot_hooks;
use super::super::reply_keyboard;
use super::bot_commands;
use super::ChatActionBar;
use super::ChatActionBarState;
use super::InlineQueryCallback;
use super::InlineQueryCallbackFn;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

impl ChatActionBar {
    /// Registers a callback that receives the plain text of the message entry on every
    /// change (e.g. to detect `@bot query` inline queries).
    pub(crate) fn set_inline_query_callback(
        &self,
        callback: Option<Box<InlineQueryCallbackFn>>,
    ) {
        self.imp()
            .inline_query_callback
            .replace(callback.map(|cb| InlineQueryCallback(Rc::from(cb))));
    }

    /// Shows the prominent "Start" button for the current bot chat. The optional
    /// `parameter` (deep link payload) is passed to `send_bot_start_message`.
    #[allow(dead_code)]
    pub(crate) fn show_bot_start(&self, parameter: Option<String>) {
        self.imp()
            .start_parameter
            .replace(Some(parameter.unwrap_or_default()));
        self.update_stack_page();
    }


    pub(super) fn setup_bot_widgets(&self) {
        let imp = self.imp();

        // Reply keyboard panel below the entry
        imp.reply_keyboard.widget().set_parent(self);
        imp.reply_keyboard.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.on_keyboard_button(button)
        ));
        imp.keyboard_toggle_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.imp().reply_keyboard.set_revealed(button.is_active())
        ));

        // "Commands" menu
        imp.menu_list.set_menu_mode(true);
        let popover = gtk::Popover::builder()
            .has_arrow(false)
            .position(gtk::PositionType::Top)
            .halign(gtk::Align::Start)
            .child(imp.menu_list.widget())
            .css_classes(["menu", "bot-commands-popover"])
            .build();
        popover.connect_show(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.hide_autocomplete()
        ));
        imp.bot_commands_button.set_popover(Some(&popover));
        imp.menu_list.set_on_pick(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            popover,
            move |command| {
                popover.popdown();
                obj.send_command(command);
            }
        ));
        let _ = imp.menu_popover.set(popover);

        // Mini App menu button
        imp.bot_web_app_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.open_menu_web_app()
        ));

        // Keyboard navigation for the `/` autocomplete (runs before the text view)
        let key_controller = gtk::EventControllerKey::new();
        key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifier| obj.handle_autocomplete_key(key, modifier)
        ));
        imp.message_entry.add_controller(key_controller);
    }

    /// Clears everything that depends on the previously opened chat.
    pub(super) fn reset_bot_state(&self) {
        let imp = self.imp();

        imp.bot_commands.take();
        imp.bot_menu_button.take();
        imp.start_parameter.take();
        imp.keyboard_dismissed_for.set(0);
        imp.force_reply_for.set(0);

        self.hide_autocomplete();
        self.update_bot_ui();
        self.apply_reply_markup(None);
    }

    pub(super) fn needs_bot_start(&self, chat: &model::Chat, user: &model::User) -> bool {
        let imp = self.imp();
        user.is_bot()
            && imp.bot_started_chat.get() != chat.id()
            && (imp.start_parameter.borrow().is_some() || chat.last_message().is_none())
    }

    pub(super) async fn start_bot(&self) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };

        let target_chat_id = chat.id();
        let target_topic_id = imp.topic_id.borrow().clone();
        let parameter = imp.start_parameter.borrow().clone().unwrap_or_default();
        imp.start_bot_button.set_sensitive(false);

        let result = chat
            .session_()
            .send_bot_start_message(user.id(), target_chat_id, parameter)
            .await;

        imp.start_bot_button.set_sensitive(true);

        match result {
            Ok(_) => {
                imp.bot_started_chat.set(target_chat_id);
                if self.chat().map(|c| c.id()) == Some(target_chat_id)
                    && *imp.topic_id.borrow() == target_topic_id
                {
                    imp.start_parameter.take();
                    self.update_stack_page();
                    imp.message_entry.grab_focus();
                }
            }
            Err(e) => {
                log::warn!("Failed to start bot: {e:?}");
                utils::show_toast(
                    self,
                    gettext_f("Failed to start the bot: {error}", &[("error", &e.message)]),
                );
            }
        }
    }

    /// Loads the commands and the menu button for the current chat (private bots and group bots).
    pub(super) fn fetch_bot_info(&self) {
        let imp = self.imp();
        let generation = imp.bot_info_generation.get() + 1;
        imp.bot_info_generation.set(generation);

        let Some(chat) = self.chat() else {
            return;
        };
        let target_chat_id = chat.id();
        let session = chat.session_();

        match chat.chat_type() {
            model::ChatType::Private(user) if user.is_bot() => {
                let user_id = user.id();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result = session.get_user_full_info(user_id).await;
                        let imp = obj.imp();
                        if imp.bot_info_generation.get() != generation
                            || obj.chat().map(|c| c.id()) != Some(target_chat_id)
                        {
                            return;
                        }

                        match result {
                            Ok(info) => {
                                let bot_info = info.bot_info;
                                imp.bot_commands.replace(
                                    bot_info
                                        .as_ref()
                                        .map(|b| b.commands.clone())
                                        .unwrap_or_default(),
                                );
                                imp.bot_menu_button
                                    .replace(bot_info.and_then(|b| b.menu_button));
                                obj.update_bot_ui();
                            }
                            Err(e) => {
                                log::warn!("Failed to get bot info (user={user_id}): {e:?}")
                            }
                        }
                    }
                ));
            }
            model::ChatType::BasicGroup(group) => {
                let group_id = group.id();
                let chat_info = model::ChatInfoDomain::from_session(&session);
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result = chat_info.get_basic_group_full_info(group_id).await;
                        let imp = obj.imp();
                        if imp.bot_info_generation.get() != generation
                            || obj.chat().map(|c| c.id()) != Some(target_chat_id)
                        {
                            return;
                        }
                        if let Ok(info) = result {
                            let commands: Vec<tdlib::types::BotCommand> = info
                                .bot_commands
                                .into_iter()
                                .flat_map(|bc| bc.commands)
                                .collect();
                            imp.bot_commands.replace(commands);
                            imp.bot_menu_button.replace(None);
                            obj.update_bot_ui();
                        }
                    }
                ));
            }
            model::ChatType::Supergroup(sg) if !sg.is_channel() => {
                let sg_id = sg.id();
                let chat_info = model::ChatInfoDomain::from_session(&session);
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result = chat_info.get_supergroup_full_info(sg_id).await;
                        let imp = obj.imp();
                        if imp.bot_info_generation.get() != generation
                            || obj.chat().map(|c| c.id()) != Some(target_chat_id)
                        {
                            return;
                        }
                        if let Ok(info) = result {
                            let commands: Vec<tdlib::types::BotCommand> = info
                                .bot_commands
                                .into_iter()
                                .flat_map(|bc| bc.commands)
                                .collect();
                            imp.bot_commands.replace(commands);
                            imp.bot_menu_button.replace(None);
                            obj.update_bot_ui();
                        }
                    }
                ));
            }
            _ => {}
        }
    }

    /// Shows or hides the "Commands" / Mini App menu buttons.
    pub(super) fn update_bot_ui(&self) {
        let imp = self.imp();

        let menu_button = imp
            .bot_menu_button
            .borrow()
            .clone()
            .filter(|b| !b.url.is_empty());
        let has_commands = !imp.bot_commands.borrow().is_empty();

        match &menu_button {
            Some(menu_button) => {
                let label = if menu_button.text.is_empty() {
                    gettext("Open")
                } else {
                    menu_button.text.clone()
                };
                imp.bot_web_app_button.set_label(&label);
                imp.bot_web_app_button.set_visible(true);
            }
            None => imp.bot_web_app_button.set_visible(false),
        }

        // Keep `/` commands accessible whenever the bot exposes commands.
        imp.bot_commands_button.set_visible(has_commands);
        imp.menu_list.set_commands(imp.bot_commands.borrow().iter());

        self.update_command_autocomplete();
    }

    pub(super) fn open_menu_web_app(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };
        let Some(menu_button) = self.imp().bot_menu_button.borrow().clone() else {
            return;
        };

        bot_hooks::open_web_app(
            self,
            bot_hooks::BotWebAppRequest {
                chat,
                bot_user_id: user.id(),
                url: menu_button.url,
                button_text: menu_button.text,
                source: bot_hooks::BotWebAppSource::MenuButton,
            },
        );
    }

    /// Sends `/command` right away.
    pub(super) fn send_command(&self, command: &tdlib::types::BotCommand) {
        self.hide_autocomplete();
        let text = bot_commands::command_text(command);

        // Remove the partially typed command, if any
        if self
            .imp()
            .message_entry
            .formatted_text()
            .is_some_and(|f| bot_commands::command_query(&f.0.text).is_some())
        {
            self.set_entry_text_silently(None);
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = obj.send_plain_text(text).await {
                    log::warn!("Failed to send bot command: {e:?}");
                    utils::show_toast(&obj, gettext("Failed to send message"));
                }
            }
        ));
    }

    /// Fills the entry with `/command ` so that arguments can be typed.
    pub(super) fn complete_command(&self, command: &tdlib::types::BotCommand) {
        self.hide_autocomplete();
        self.prefill_text(&format!("{} ", bot_commands::command_text(command)));
    }

    pub(super) fn hide_autocomplete(&self) {
        if let Some((popover, _)) = self.imp().autocomplete.borrow().as_ref() {
            popover.popdown();
        }
    }

    pub(super) fn ensure_autocomplete(&self) -> (gtk::Popover, bot_commands::CommandList) {
        let imp = self.imp();
        if let Some(existing) = imp.autocomplete.borrow().clone() {
            return existing;
        }

        let list = bot_commands::CommandList::new();
        let popover = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .position(gtk::PositionType::Top)
            .halign(gtk::Align::Start)
            .focusable(false)
            .child(list.widget())
            .css_classes(["menu", "bot-commands-popover"])
            .build();
        popover.set_parent(&*imp.message_entry);

        list.set_on_pick(clone!(
            #[weak(rename_to = obj)]
            self,
            move |command| obj.send_command(command)
        ));

        imp.autocomplete
            .replace(Some((popover.clone(), list.clone())));
        (popover, list)
    }

    /// Shows the commands matching the `/…` text being typed.
    pub(super) fn update_command_autocomplete(&self) {
        let imp = self.imp();

        let text = imp
            .message_entry
            .formatted_text()
            .map(|f| f.0.text)
            .unwrap_or_default();
        let is_editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));

        let matches: Vec<tdlib::types::BotCommand> = if is_editing {
            Vec::new()
        } else {
            let commands = imp.bot_commands.borrow();
            match bot_commands::command_query(&text) {
                Some(query) if !commands.is_empty() => {
                    bot_commands::filter_commands(&commands, query)
                        .into_iter()
                        .cloned()
                        .collect()
                }
                _ => Vec::new(),
            }
        };

        if matches.is_empty() {
            self.hide_autocomplete();
            return;
        }

        let (popover, list) = self.ensure_autocomplete();
        list.set_commands(&matches);
        if !popover.is_visible() {
            popover.popup();
        }
    }

    pub(super) fn handle_autocomplete_key(
        &self,
        key: gdk::Key,
        modifier: gdk::ModifierType,
    ) -> glib::Propagation {
        let imp = self.imp();

        let autocomplete = imp.autocomplete.borrow().clone();
        let Some((popover, list)) = autocomplete.filter(|(p, _)| p.is_visible()) else {
            return glib::Propagation::Proceed;
        };
        let _ = popover;

        match key {
            gdk::Key::Down => {
                list.move_selection(1);
                glib::Propagation::Stop
            }
            gdk::Key::Up => {
                list.move_selection(-1);
                glib::Propagation::Stop
            }
            gdk::Key::Escape => {
                self.hide_autocomplete();
                glib::Propagation::Stop
            }
            gdk::Key::Tab => match list.selected_command() {
                Some(command) => {
                    self.complete_command(&command);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            },
            gdk::Key::Return | gdk::Key::KP_Enter => {
                let has_ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
                let has_other = modifier
                    .intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK);
                let would_send = if crate::application::send_with_ctrl_enter() {
                    has_ctrl && !has_other
                } else {
                    !has_ctrl && !has_other
                };
                if !would_send {
                    return glib::Propagation::Proceed;
                }

                // If the command is already fully typed, let the normal send path handle it.
                let text = imp
                    .message_entry
                    .formatted_text()
                    .map(|f| f.0.text)
                    .unwrap_or_default();
                let exact = bot_commands::command_query(&text).is_some_and(|query| {
                    bot_commands::is_exact_match(&imp.bot_commands.borrow(), query)
                });
                if exact {
                    return glib::Propagation::Proceed;
                }

                match list.selected_command() {
                    Some(command) => {
                        self.send_command(&command);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            }
            _ => glib::Propagation::Proceed,
        }
    }

    pub(super) fn notify_inline_query_callback(&self) {
        let callback = self.imp().inline_query_callback.borrow().clone();
        if let Some(callback) = callback {
            let text = self
                .imp()
                .message_entry
                .formatted_text()
                .map(|f| f.0.text)
                .unwrap_or_default();
            (callback.0)(self, &text);
        }
    }

    /// Re-evaluates which message carries the active reply markup of the chat.
    pub(super) fn update_reply_markup(&self) {
        let imp = self.imp();
        let generation = imp.markup_generation.get() + 1;
        imp.markup_generation.set(generation);

        let Some(chat) = self.chat() else {
            self.apply_reply_markup(None);
            return;
        };

        let message_id = chat.reply_markup_message_id();
        if message_id == 0 {
            self.apply_reply_markup(None);
            return;
        }

        if let Some(message) = chat.message(message_id) {
            self.apply_reply_markup(Some(&message));
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match chat.fetch_message(message_id).await {
                    Ok(message) => {
                        if obj.imp().markup_generation.get() == generation {
                            obj.apply_reply_markup(Some(&message));
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to fetch reply markup message {message_id}: {e:?}");
                    }
                }
            }
        ));
    }

    /// Shows the reply keyboard / force-reply state described by `message`'s reply markup.
    pub(super) fn apply_reply_markup(&self, message: Option<&model::Message>) {
        use tdlib::enums::ReplyMarkup;

        let imp = self.imp();

        if let (Some(old), Some(handler)) =
            (imp.keyboard_message.upgrade(), imp.keyboard_handler.take())
        {
            old.disconnect(handler);
        }
        imp.keyboard_message.set(message);

        let previous_force_reply = imp.force_reply_for.replace(0);
        let mut placeholder: Option<String> = None;
        let mut keyboard_shown = false;

        if let Some(message) = message {
            let handler = message.connect_reply_markup_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.update_reply_markup()
            ));
            imp.keyboard_handler.replace(Some(handler));

            match message.reply_markup() {
                Some(ReplyMarkup::ShowKeyboard(keyboard)) => {
                    imp.reply_keyboard.populate(&keyboard);
                    imp.keyboard_toggle_button.set_visible(true);
                    imp.keyboard_toggle_button
                        .set_active(imp.keyboard_dismissed_for.get() != message.id());
                    placeholder = Some(keyboard.input_field_placeholder)
                        .filter(|placeholder| !placeholder.is_empty());
                    keyboard_shown = true;
                }
                Some(ReplyMarkup::ForceReply(force_reply)) => {
                    imp.force_reply_for.set(message.id());
                    if matches!(imp.state.get(), ChatActionBarState::Composing) {
                        self.set_state(ChatActionBarState::Replying(message.id()));
                    }
                    placeholder = Some(force_reply.input_field_placeholder)
                        .filter(|placeholder| !placeholder.is_empty());
                }
                _ => {}
            }
        }

        if !keyboard_shown {
            imp.keyboard_toggle_button.set_visible(false);
            imp.keyboard_toggle_button.set_active(false);
            imp.reply_keyboard.clear();
        }

        // Leave the force-reply state once it is no longer requested.
        if previous_force_reply != 0
            && previous_force_reply != imp.force_reply_for.get()
            && imp.state.get() == ChatActionBarState::Replying(previous_force_reply)
        {
            self.set_state(ChatActionBarState::Composing);
        }

        let placeholder = placeholder.unwrap_or_else(|| gettext("Message"));
        imp.message_entry
            .set_placeholder_text(Some(placeholder.as_str()));
    }

    pub(super) fn on_keyboard_button(&self, button: &tdlib::types::KeyboardButton) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let message_id = chat.reply_markup_message_id();
        if message_id == 0 {
            return;
        }

        if imp.reply_keyboard.one_time() {
            imp.keyboard_dismissed_for.set(message_id);
            imp.keyboard_toggle_button.set_active(false);
        }

        let button = button.clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                reply_keyboard::handle_keyboard_button(&obj, message_id, button).await;
            }
        ));
    }

    /// The message entry, e.g. to observe or edit the text being composed.
    pub(crate) fn message_entry(&self) -> ui::MessageEntry {
        self.imp().message_entry.get()
    }

    /// Replaces the content of the message entry with `text`, focuses it and moves
    /// the cursor to the end. Used e.g. for "switch inline" buttons (`@bot query`).
    pub(crate) fn prefill_text(&self, text: &str) {
        let entry = self.message_entry();
        entry.set_formatted_text(Some(model::BoxedFormattedText(tdlib::types::FormattedText {
            text: text.to_owned(),
            entities: vec![],
        })));
        entry.grab_focus();
    }

    /// Clears the message entry and resets any active reply/edit state back to Composing.
    pub(crate) fn clear_entry_and_reply(&self) {
        self.reset();
    }

    /// Sends `text` as a plain text message (no markdown parsing).
    pub(crate) async fn send_plain_text(&self, text: String) -> Result<(), tdlib::types::Error> {
        self.send_content(tdlib::enums::InputMessageContent::InputMessageText(
            tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: vec![],
                },
                link_preview_options: None,
                clear_draft: false,
            },
        ))
        .await
    }

    /// Sends arbitrary message content to the current chat/topic, honoring the reply state.
    pub(crate) async fn send_content(
        &self,
        content: tdlib::enums::InputMessageContent,
    ) -> Result<(), tdlib::types::Error> {
        let Some(chat) = self.chat() else {
            return Err(tdlib::types::Error {
                code: -1,
                message: "No chat is opened".into(),
            });
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = self.current_reply_to();

        chat.send_message(target_topic_id.clone(), reply_to, content)
            .await?;

        if self.chat().map(|c| c.id()) == Some(target_chat_id)
            && *self.imp().topic_id.borrow() == target_topic_id
        {
            if matches!(self.imp().state.get(), ChatActionBarState::Replying(_)) {
                self.set_state(ChatActionBarState::Composing);
            }
            self.emit_message_sent();
        }
        Ok(())
    }
}
