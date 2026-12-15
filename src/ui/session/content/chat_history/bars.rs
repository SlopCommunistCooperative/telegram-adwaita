use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib::{self, clone};

use super::selection::compute_bulk_delete_mode;
use super::selection::format_copied_messages_text;
use super::selection::BulkDeleteMode;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

impl super::ChatHistory {
    pub(super) fn open_info_dialog(&self) {
        if let Some(chat) = self.chat() {
            ui::ChatInfoWindow::new(&self.parent_window(), &chat).present();
        }
    }

    pub(super) fn setup_top_bars(&self) {
        let imp = self.imp();

        let player_bar = ui::MediaPlayerBar::new();
        player_bar.connect_jump_to_message(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, chat_id, message_id| {
                if obj.chat().map(|c| c.id()) == Some(chat_id) {
                    obj.jump_to_message(message_id);
                }
            }
        ));
        imp.top_bars_box.prepend(&player_bar);

        let search_bar = ui::ChatSearchBar::new();
        search_bar.connect_jump_to_message(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, message_id| {
                obj.jump_to_message(message_id);
            }
        ));
        search_bar
            .search_bar()
            .bind_property("search-mode-enabled", &*imp.search_button, "active")
            .bidirectional()
            .sync_create()
            .build();
        imp.top_bars_box.append(&search_bar);
        let _ = imp.search_bar.set(search_bar);

        let pinned_bar = ui::PinnedMessageBar::new();
        pinned_bar.connect_jump_to_message(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, message_id| {
                obj.jump_to_message(message_id);
            }
        ));
        imp.top_bars_box.append(&pinned_bar);
        let _ = imp.pinned_bar.set(pinned_bar);

        let forum_topics_bar = ui::ForumTopicsBar::new();
        forum_topics_bar.connect_topic_selected(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, topic_id| {
                obj.set_active_topic(topic_id);
            }
        ));
        forum_topics_bar.connect_dock_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |bar| {
                obj.reparent_forum_topics_bar(bar);
            }
        ));
        imp.top_bars_box.append(&forum_topics_bar);
        let _ = imp.forum_topics_bar.set(forum_topics_bar);

        let inline_bar = ui::InlineResultsBar::new();
        let inline_clamp = adw::Clamp::builder()
            .maximum_size(800)
            .tightening_threshold(600)
            .child(&inline_bar)
            .build();
        imp.bottom_bars_box.prepend(&inline_clamp);

        imp.chat_action_bar
            .set_inline_query_callback(Some(Box::new(clone!(
                #[weak]
                inline_bar,
                move |_, text| {
                    inline_bar.on_input_text_changed(text);
                }
            ))));

        inline_bar.connect_result_sent(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.imp().chat_action_bar.clear_entry_and_reply();
                if let Some(bar) = obj.imp().inline_results_bar.get() {
                    bar.set_reply_to_message_id(None);
                }
            }
        ));

        inline_bar.connect_open_bot_chat(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, chat_id| {
                if let Some(chat) = obj.chat() {
                    let client_id = chat.session_().client_().id();
                    let _ = obj.activate_action(
                        "app.select-chat",
                        Some(&(client_id, chat_id).to_variant()),
                    );
                }
            }
        ));

        inline_bar.connect_web_app_requested(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, bot_user_id, url| {
                if let Some(chat) = obj.chat() {
                    ui::bot_hooks::open_web_app(
                        &obj,
                        ui::bot_hooks::BotWebAppRequest {
                            chat,
                            bot_user_id,
                            url,
                            button_text: String::new(),
                            source: ui::bot_hooks::BotWebAppSource::MenuButton,
                        },
                    );
                }
            }
        ));

        let _ = imp.inline_results_bar.set(inline_bar);
    }

    pub(super) fn toggle_search(&self) {
        if let Some(search_bar) = self.imp().search_bar.get() {
            search_bar.toggle_search_mode();
        }
    }

    pub(super) fn reparent_forum_topics_bar(&self, bar: &ui::ForumTopicsBar) {
        let imp = self.imp();
        if let Some(parent) = bar.parent().and_downcast::<gtk::Box>() {
            parent.remove(bar);
        }
        if bar.is_vertical() {
            imp.side_bars_box.append(bar);
        } else {
            imp.top_bars_box.append(bar);
        }
    }

    pub(super) async fn show_leave_chat_dialog(&self) {
        if let Some(chat) = self.chat() {
            let dialog = adw::AlertDialog::new(
                Some(&gettext("Leave chat?")),
                Some(&gettext("Do you want to leave this chat?")),
            );
            dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
            dialog.set_default_response(Some("no"));
            dialog.set_close_response("no");
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

            if dialog.choose_future(self.parent_window().as_ref()).await == "yes" {
                match chat.leave().await {
                    Ok(_) => {
                        utils::ancestor::<_, ui::Sidebar>(self)
                            .set_selected_chat(Option::<model::Chat>::None);
                    }
                    Err(e) => log::warn!("Failed to leave chat: {:?}", e),
                }
            }
        }
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.root()?.downcast().ok()
    }

    pub(super) fn forward_selected(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let message_ids = self.selected_message_ids_sorted();
        if message_ids.is_empty() {
            return;
        }
        let count = message_ids.len();

        let dialog = ui::ForwardDialog::new_multiple(&chat, message_ids);
        dialog.connect_forwarded(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, target_chat| {
                obj.clear_selection();
                let target_name = if target_chat.is_own_chat() {
                    gettext("Saved Messages")
                } else {
                    target_chat.title()
                };
                let toast = ngettext_f(
                    "Forwarded {count} message to {chat}",
                    "Forwarded {count} messages to {chat}",
                    count as u32,
                    &[("count", &count.to_string()), ("chat", &target_name)],
                );
                utils::show_toast(&obj, toast);
            }
        ));
        dialog.present(Some(self));
    }

    pub(super) fn copy_selected(&self) {
        let messages = self.collect_selected_messages_ascending();
        let texts: Vec<String> = messages.iter().filter_map(|m| m.plain_text()).collect();
        let copied_count = texts.len();

        if let Some(combined) = format_copied_messages_text(&texts) {
            self.clipboard().set_text(&combined);
            self.clear_selection();
            let toast = ngettext_f(
                "Copied {count} message to clipboard",
                "Copied {count} messages to clipboard",
                copied_count as u32,
                &[("count", &copied_count.to_string())],
            );
            utils::show_toast(self, toast);
        } else {
            utils::show_toast(self, gettext("Selected messages have no text to copy"));
        }
    }

    pub(super) async fn delete_selected(&self) {
        let imp = self.imp();
        if imp.is_deleting_selected.replace(true) {
            return;
        }
        self.action_set_enabled("chat-history.delete-selected", false);

        let result = self.delete_selected_inner().await;

        imp.is_deleting_selected.set(false);
        self.sync_selection_ui();

        if let Some(toast) = result {
            utils::show_toast(self, toast);
        }
    }

    async fn delete_selected_inner(&self) -> Option<String> {
        let chat = self.chat()?;
        let chat_id = chat.id();
        let message_ids = self.selected_message_ids_sorted();
        if message_ids.is_empty() {
            return None;
        }

        let messages = self.collect_selected_messages_ascending();
        for msg in &messages {
            if !msg.properties_fetched() {
                msg.fetch_properties().await;
            }
        }

        if self.chat().map(|c| c.id()) != Some(chat_id) {
            return None;
        }

        let is_supergroup_or_channel =
            matches!(chat.chat_type(), model::ChatType::Supergroup(_));
        let caps: Vec<(bool, bool, bool)> = if messages.is_empty() {
            message_ids.iter().map(|_| (false, true, true)).collect()
        } else {
            messages
                .iter()
                .map(|m| {
                    (
                        m.properties_fetched(),
                        m.can_be_deleted_only_for_self_cached(),
                        m.can_be_deleted_for_all_users_cached(),
                    )
                })
                .collect()
        };

        let delete_mode =
            compute_bulk_delete_mode(chat.is_own_chat(), is_supergroup_or_channel, &caps);
        if delete_mode == BulkDeleteMode::Unavailable {
            return Some(gettext("Selected messages cannot be deleted"));
        }

        let count = message_ids.len();
        let count_str = count.to_string();
        let heading = ngettext_f(
            "Delete {count} Message?",
            "Delete {count} Messages?",
            count as u32,
            &[("count", &count_str)],
        );
        let body = match delete_mode {
            BulkDeleteMode::AlwaysRevoke if !chat.is_own_chat() => ngettext_f(
                "This will delete {count} selected message for everyone in this chat.",
                "This will delete {count} selected messages for everyone in this chat.",
                count as u32,
                &[("count", &count_str)],
            ),
            _ => ngettext_f(
                "Are you sure you want to delete {count} selected message?",
                "Are you sure you want to delete {count} selected messages?",
                count as u32,
                &[("count", &count_str)],
            ),
        };

        let alert = adw::AlertDialog::builder()
            .heading(&heading)
            .body(&body)
            .default_response("cancel")
            .close_response("cancel")
            .build();

        let revoke_checkbox = if delete_mode == BulkDeleteMode::OptionalRevoke {
            let check = gtk::CheckButton::builder()
                .label(gettext("Delete for everyone"))
                .halign(gtk::Align::Center)
                .build();
            alert.set_extra_child(Some(&check));
            Some(check)
        } else {
            None
        };

        alert.add_response("cancel", &gettext("Cancel"));
        alert.add_response("delete", &gettext("Delete"));
        alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

        let response = alert.choose_future(Some(self)).await;
        if response != "delete" {
            return None;
        }

        if self.chat().map(|c| c.id()) != Some(chat_id) {
            return None;
        }

        let revoke = match delete_mode {
            BulkDeleteMode::AlwaysRevoke => true,
            BulkDeleteMode::OptionalRevoke => revoke_checkbox
                .as_ref()
                .map(|c| c.is_active())
                .unwrap_or(false),
            BulkDeleteMode::SelfOnly | BulkDeleteMode::Unavailable => false,
        };

        let chat = self.chat()?;
        match chat.delete_messages(message_ids, revoke).await {
            Ok(()) => {
                self.clear_selection();
                Some(ngettext_f(
                    "Deleted {count} message",
                    "Deleted {count} messages",
                    count as u32,
                    &[("count", &count_str)],
                ))
            }
            Err(e) => {
                log::warn!("Failed to delete {count} messages (revoke={revoke}): {e:?}");
                Some(gettext_f(
                    "Failed to delete messages: {error}",
                    &[("error", &e.message)],
                ))
            }
        }
    }
}
