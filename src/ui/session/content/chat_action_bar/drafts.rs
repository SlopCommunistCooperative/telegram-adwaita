use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::{can_send_messages, can_send_voice_notes, ChatActionBar, ChatActionBarState};
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

impl ChatActionBar {
    pub(super) fn cancel_action(&self) {
        use ChatActionBarState::*;

        if let Editing(_) = self.imp().state.get() {
            // If we were editing, go back to the previous state by loading the
            // draft message if we have one, otherwise just reset everything
            // and go back to the "Composing" state.
            if let Some(draft_message) = self.chat().and_then(|c| c.draft_message()) {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            // We were probably replying, so just go back to "Composing" state
            self.set_state(Composing);
        }
    }

    pub(super) fn set_entry_text_silently(&self, text: Option<model::BoxedFormattedText>) {
        let imp = self.imp();
        let prev = imp.suppress_typing.replace(true);
        imp.message_entry.set_formatted_text(text);
        imp.suppress_typing.set(prev);
    }

    pub(super) fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        let old_state = imp.state.get();
        if old_state == state {
            return;
        }

        // If we were editing, reset the message entry
        if let ChatActionBarState::Editing(_) = old_state {
            self.set_entry_text_silently(None);
        }

        // If the new state is "Editing", save the current
        // message composition state as draft message first (non-blocking)
        if let ChatActionBarState::Editing(_) = state {
            imp.is_loading_draft.set(false);
            imp.draft_load_generation
                .set(imp.draft_load_generation.get().wrapping_add(1));
            if let Some(chat) = self.chat() {
                self.spawn_save_draft_for_chat(&chat, old_state);
            }
        }

        imp.state.set(state);

        self.update_top_bar();
        self.update_send_button();

        if let ChatActionBarState::Editing(message_id) = state {
            self.load_message_to_edit(message_id);
        }
    }

    fn update_top_bar(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Composing => {
                imp.top_bar_title_label.set_text(None);
                imp.top_bar_message_label.set_text(None);
                imp.top_bar_revealer.set_reveal_child(false);
            }
            Replying(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    // TODO: Make these labels auto update
                    imp.top_bar_title_label
                        .set_text(Some(&strings::message_sender(&message.sender(), true)));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            Editing(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&gettext("Edit Message")));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image.set_icon_name(Some("edit-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
        }
    }

    fn update_send_button(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Editing(_) => {
                imp.send_message_button.set_icon_name("done-symbolic");
            }
            _ => {
                imp.send_message_button.set_icon_name("go-up-symbolic");
            }
        }
        self.update_send_or_record_buttons();
    }

    pub(super) fn update_send_or_record_buttons(&self) {
        let imp = self.imp();
        let has_text = imp
            .message_entry
            .formatted_text()
            .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
            .unwrap_or_default();
        let is_editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));
        let can_voice = self
            .chat()
            .map(|c| can_send_voice_notes(&c))
            .unwrap_or(false);

        let show_mic = !has_text && !is_editing && can_voice;
        imp.record_voice_button.set_visible(show_mic);
        imp.send_message_button.set_visible(!show_mic);
    }

    fn load_message_to_edit(&self, id: MessageId) {
        if let Some(chat) = self.chat() {
            let chat_id = chat.id();

            if let Some(message) = chat.message(id) {
                let text = message.with_content(|content| match content {
                    tdlib::enums::MessageContent::MessageText(data) => Some(data.text.clone()),
                    tdlib::enums::MessageContent::MessagePhoto(data) => Some(data.caption.clone()),
                    tdlib::enums::MessageContent::MessageVideo(data) => Some(data.caption.clone()),
                    tdlib::enums::MessageContent::MessageDocument(data) => {
                        Some(data.caption.clone())
                    }
                    tdlib::enums::MessageContent::MessageAnimation(data) => {
                        Some(data.caption.clone())
                    }
                    tdlib::enums::MessageContent::MessageAudio(data) => Some(data.caption.clone()),
                    other => {
                        log::warn!("Editing is not yet supported for message content: {other:?}");
                        None
                    }
                });

                if let Some(text) = text {
                    let target_topic_id = self.imp().topic_id.borrow().clone();
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[strong]
                        chat,
                        async move {
                            match chat.get_markdown_text(text).await {
                                Ok(markdown_text) => {
                                    if obj.imp().state.get() == ChatActionBarState::Editing(id)
                                        && obj.chat().map(|c| c.id()) == Some(chat_id)
                                        && *obj.imp().topic_id.borrow() == target_topic_id
                                    {
                                        obj.set_entry_text_silently(Some(
                                            model::BoxedFormattedText(markdown_text),
                                        ));
                                    }
                                }
                                Err(e) => {
                                    log::warn!("Failed to get markdown text for edit: {e:?}");
                                }
                            }
                        }
                    ));
                } else {
                    self.cancel_action();
                }
            }
        }
    }

    pub(super) fn reset(&self) {
        let imp = self.imp();
        imp.is_loading_draft.set(false);
        imp.draft_load_generation
            .set(imp.draft_load_generation.get().wrapping_add(1));
        self.set_state(ChatActionBarState::Composing);
        self.set_entry_text_silently(None);
    }

    async fn compose_text_message_for(
        &self,
        chat: &model::Chat,
    ) -> Option<tdlib::enums::InputMessageContent> {
        let text = self.imp().message_entry.formatted_text().map(|f| f.0)?;
        let formatted_text = ui::MessageEntry::parse_formatted_markdown(chat, text).await;
        let content = tdlib::types::InputMessageText {
            text: formatted_text,
            link_preview_options: None,
            clear_draft: true,
        };

        Some(tdlib::enums::InputMessageContent::InputMessageText(content))
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        let imp = self.imp();
        if *imp.topic_id.borrow() != topic_id {
            imp.is_loading_draft.set(false);
            imp.draft_load_generation
                .set(imp.draft_load_generation.get().wrapping_add(1));
            imp.topic_id.replace(topic_id);
        }
    }

    pub(super) fn current_reply_to(&self) -> Option<tdlib::enums::InputMessageReplyTo> {
        match self.imp().state.get() {
            ChatActionBarState::Replying(message_id) if message_id != 0 => {
                Some(tdlib::enums::InputMessageReplyTo::Message(
                    tdlib::types::InputMessageReplyToMessage {
                        message_id,
                        quote: None,
                        checklist_task_id: 0,
                    },
                ))
            }
            _ => None,
        }
    }

    pub(super) async fn edit_message(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let ChatActionBarState::Editing(message_id) = self.imp().state.get() else {
            return;
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();

        if let Some(message) = self.compose_text_message_for(&chat).await {
            let result = chat.edit_message_text(message_id, message).await;
            if let Err(e) = result {
                log::warn!("Error editing a text message: {:?}", e);
            }

            if self.chat().map(|c| c.id()) == Some(target_chat_id)
                && *self.imp().topic_id.borrow() == target_topic_id
            {
                self.cancel_action();
            }
        }
    }

    pub(super) async fn send_text_message(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let target_reply_to = self.current_reply_to();

        if let Some(message) = self.compose_text_message_for(&chat).await {
            // Send the message
            let result = chat
                .send_message(target_topic_id.clone(), target_reply_to, message)
                .await;
            let sent_ok = match result {
                Ok(_) => true,
                Err(e) => {
                    log::warn!("Error sending a message: {:?}", e);
                    false
                }
            };

            if self.chat().map(|c| c.id()) == Some(target_chat_id)
                && *self.imp().topic_id.borrow() == target_topic_id
            {
                self.reset();
                if sent_ok {
                    self.emit_message_sent();
                }
            }
        }
    }

    pub(super) fn spawn_save_draft_for_chat(
        &self,
        chat: &model::Chat,
        state: ChatActionBarState,
    ) {
        if self.imp().is_loading_draft.get()
            || !can_send_messages(chat)
            || matches!(state, ChatActionBarState::Editing(_))
        {
            return;
        }

        let current_text = self.imp().message_entry.formatted_text().map(|f| f.0);
        let reply_message_id = match state {
            ChatActionBarState::Replying(message_id) if message_id != 0 => Some(message_id),
            _ => None,
        };

        let existing_draft = chat.draft_message();
        if is_draft_unchanged(
            existing_draft.as_ref().map(|d| &d.0),
            current_text.as_ref(),
            reply_message_id,
        ) {
            return;
        }

        let topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = reply_message_id.map(|message_id| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
            })
        });

        let chat = chat.clone();
        utils::spawn(async move {
            let draft_message = if let Some(text) = current_text.filter(|t| !t.text.is_empty()) {
                let parsed = ui::MessageEntry::parse_formatted_markdown(&chat, text).await;

                let date = glib::DateTime::now_local()
                    .map(|dt| dt.to_unix() as i32)
                    .unwrap_or(0);

                Some(tdlib::types::DraftMessage {
                    reply_to,
                    date,
                    input_message_text: tdlib::enums::InputMessageContent::InputMessageText(
                        tdlib::types::InputMessageText {
                            text: parsed,
                            link_preview_options: None,
                            clear_draft: true,
                        },
                    ),
                    effect_id: 0,
                    suggested_post_info: None,
                })
            } else {
                None
            };

            if let Err(e) = chat.update_draft_message(topic_id, draft_message).await {
                log::warn!("Error setting a draft message: {e:?}");
            }
        });
    }

    pub(super) fn load_draft_message(&self, message: model::BoxedDraftMessage) {
        let imp = self.imp();

        if let Some(tdlib::enums::InputMessageReplyTo::Message(reply_to)) = &message.0.reply_to {
            self.set_state(ChatActionBarState::Replying(reply_to.message_id));
        } else {
            self.set_state(ChatActionBarState::Composing);
        }

        if let tdlib::enums::InputMessageContent::InputMessageText(content) =
            message.0.input_message_text
        {
            if content.text.entities.is_empty() {
                imp.is_loading_draft.set(false);
                imp.draft_load_generation
                    .set(imp.draft_load_generation.get().wrapping_add(1));
                self.set_entry_text_silently(Some(model::BoxedFormattedText(content.text)));
            } else if let Some(chat) = self.chat() {
                let target_chat_id = chat.id();
                let target_topic_id = imp.topic_id.borrow().clone();
                let gen = imp.draft_load_generation.get().wrapping_add(1);
                imp.draft_load_generation.set(gen);
                imp.is_loading_draft.set(true);
                self.set_entry_text_silently(None);

                let fallback_text = content.text;
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[strong]
                    chat,
                    async move {
                        let result = chat.get_markdown_text(fallback_text.clone()).await;
                        let imp = obj.imp();
                        if imp.draft_load_generation.get() != gen
                            || obj.chat().map(|c| c.id()) != Some(target_chat_id)
                            || *imp.topic_id.borrow() != target_topic_id
                        {
                            return;
                        }
                        imp.is_loading_draft.set(false);
                        let formatted = match result {
                            Ok(markdown_text) => markdown_text,
                            Err(e) => {
                                log::warn!("Failed to get markdown text for draft: {e:?}");
                                fallback_text
                            }
                        };
                        obj.set_entry_text_silently(Some(model::BoxedFormattedText(formatted)));
                    }
                ));
            } else {
                imp.is_loading_draft.set(false);
                self.set_entry_text_silently(Some(model::BoxedFormattedText(content.text)));
            }
        } else {
            log::warn!(
                "Unexpected draft message type: {:?}",
                message.0.input_message_text
            );
            imp.is_loading_draft.set(false);
            self.set_entry_text_silently(None);
        }
    }

    pub(super) async fn send_chat_action(&self, action: tdlib::enums::ChatAction) {
        let imp = self.imp();
        if imp.chat_action_in_cooldown.get() {
            return;
        }

        if let Some(chat) = self.chat() {
            let topic_id = imp.topic_id.borrow().clone();

            // Enable chat action cooldown right away
            imp.chat_action_in_cooldown.set(true);

            // Send typing action
            let result = chat.send_chat_action(topic_id, Some(action)).await;
            if result.is_ok() {
                glib::timeout_add_seconds_local_once(
                    5,
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move || {
                            obj.imp().chat_action_in_cooldown.set(false);
                        }
                    ),
                );
            } else {
                imp.chat_action_in_cooldown.set(false);
            }
        }
    }

    pub(crate) fn reply_to_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Replying(id));
    }

    pub(crate) fn edit_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Editing(id));
    }
}

fn is_draft_unchanged(
    existing_draft: Option<&tdlib::types::DraftMessage>,
    current_text: Option<&tdlib::types::FormattedText>,
    reply_message_id: Option<i64>,
) -> bool {
    let existing_content = existing_draft.and_then(|d| match &d.input_message_text {
        tdlib::enums::InputMessageContent::InputMessageText(content) => Some(&content.text),
        _ => None,
    });
    let existing_text = existing_content.map(|t| t.text.as_str());
    let existing_entities = existing_content.map(|t| t.entities.as_slice()).unwrap_or(&[]);
    let existing_reply_id = existing_draft.and_then(|d| match &d.reply_to {
        Some(tdlib::enums::InputMessageReplyTo::Message(r)) if r.message_id != 0 => {
            Some(r.message_id)
        }
        _ => None,
    });

    let new_text_str = current_text
        .map(|t| t.text.as_str())
        .filter(|t| !t.is_empty());
    let new_entities = current_text
        .filter(|t| !t.text.is_empty())
        .map(|t| t.entities.as_slice())
        .unwrap_or(&[]);

    existing_text == new_text_str
        && existing_reply_id == reply_message_id
        && existing_entities == new_entities
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdlib::enums::{InputMessageContent, TextEntityType};
    use tdlib::types::{
        DraftMessage, FormattedText, InputMessageText, TextEntity, TextEntityTypeCustomEmoji,
    };

    #[test]
    fn draft_unchanged_detects_empty_and_custom_emoji_changes() {
        assert!(is_draft_unchanged(None, None, None));

        let empty_ft = FormattedText {
            text: String::new(),
            entities: vec![],
        };
        assert!(is_draft_unchanged(None, Some(&empty_ft), None));

        let plain = FormattedText {
            text: "🔥".to_string(),
            entities: vec![],
        };
        let custom = FormattedText {
            text: "🔥".to_string(),
            entities: vec![TextEntity {
                offset: 0,
                length: 2,
                r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                    custom_emoji_id: 99,
                }),
            }],
        };
        let saved = DraftMessage {
            reply_to: None,
            date: 0,
            input_message_text: InputMessageContent::InputMessageText(InputMessageText {
                text: plain.clone(),
                link_preview_options: None,
                clear_draft: true,
            }),
            effect_id: 0,
            suggested_post_info: None,
        };

        assert!(is_draft_unchanged(Some(&saved), Some(&plain), None));
        assert!(!is_draft_unchanged(Some(&saved), Some(&custom), None));
        assert!(!is_draft_unchanged(Some(&saved), Some(&plain), Some(123)));
    }
}
