use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::cells::InlineResultEntry;
use super::model::{
    bot_info_from_user, describe_result, layout_for_kinds, BotInfo, ResultInfo, ResultsLayout,
};
use super::{HeaderAction, InlineResultsBar};
use crate::model as app_model;
use crate::utils;

impl InlineResultsBar {
    pub(super) async fn run_query(
        &self,
        generation: u64,
        username: String,
        query: String,
        offset: String,
    ) {
        let imp = self.imp();
        let first_page = offset.is_empty();

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let session = chat.session_();

        let bot = self.resolve_bot(&session, &username).await;
        if !imp.paging.borrow().is_current(generation) {
            return;
        }
        let Some(bot) = bot else {
            // Not an inline bot (e.g. a plain `@mention`): stay silent and hidden.
            imp.paging.borrow_mut().fail(generation);
            imp.revealer.set_reveal_child(false);
            return;
        };

        let previous = imp.active_bot.replace(Some(bot.clone()));
        if previous.as_ref() != Some(&bot) {
            self.clear_results();
        }
        imp.paging.borrow_mut().loading = true;
        imp.revealer.set_reveal_child(true);
        self.update_status();

        let result = chat
            .get_inline_query_results(bot.user_id, query, offset)
            .await;

        if !imp.paging.borrow().is_current(generation) {
            return;
        }

        match result {
            Ok(results) => {
                self.apply_page(generation, results, first_page);
            }
            Err(e) => {
                log::debug!("Inline query failed: {e:?}");
                imp.paging.borrow_mut().fail(generation);
                if first_page {
                    self.clear_results();
                }
                self.update_status();
            }
        }
    }

    async fn resolve_bot(
        &self,
        session: &app_model::ClientStateSession,
        username: &str,
    ) -> Option<BotInfo> {
        let client_id = session.client_().id();
        let key = (client_id, username.to_ascii_lowercase());
        if let Some(cached) = self.imp().bot_cache.borrow().get(&key) {
            return cached.clone();
        }

        let user = match session.resolve_public_bot_user(username.to_owned()).await {
            Ok(Some(user)) => user,
            Ok(None) => {
                self.imp().bot_cache.borrow_mut().insert(key, None);
                return None;
            }
            Err(e) => {
                log::debug!("Could not load inline bot user: {e:?}");
                return None;
            }
        };

        let info = bot_info_from_user(&user);
        self.imp().bot_cache.borrow_mut().insert(key, info.clone());
        info
    }

    pub(super) fn load_more(&self) {
        let imp = self.imp();

        let Some((query_username, query)) = imp.active_key.borrow().clone() else {
            return;
        };
        let (generation, offset) = {
            let mut paging = imp.paging.borrow_mut();
            if !paging.can_load_more() {
                return;
            }
            paging.loading = true;
            (paging.generation, paging.next_offset.clone())
        };

        self.update_status();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.run_query(generation, query_username, query, offset)
                    .await;
            }
        ));
    }

    fn apply_page(
        &self,
        generation: u64,
        results: tdlib::types::InlineQueryResults,
        first_page: bool,
    ) {
        let imp = self.imp();

        if first_page {
            self.clear_results();
            self.apply_header_button(results.button.as_ref());
        }

        let infos: Vec<ResultInfo> = results.results.iter().map(describe_result).collect();
        let layout = imp
            .paging
            .borrow()
            .layout
            .or_else(|| layout_for_kinds(infos.iter().map(|info| info.kind)));

        if let Some(layout) = layout {
            if let (Some(store), Some(selection), Some(grid_view), Some(list_view)) = (
                imp.store.get(),
                imp.selection.get(),
                imp.grid_view.get(),
                imp.list_view.get(),
            ) {
                let objects: Vec<glib::Object> = infos
                    .iter()
                    .cloned()
                    .map(|info| {
                        glib::BoxedAnyObject::new(InlineResultEntry {
                            inline_query_id: results.inline_query_id,
                            info,
                        })
                        .upcast()
                    })
                    .collect();
                store.splice(store.n_items(), 0, &objects);

                match layout {
                    ResultsLayout::MediaGrid => {
                        list_view.set_model(None::<&gtk::SelectionModel>);
                        if grid_view.model().is_none() {
                            grid_view.set_model(Some(selection));
                        }
                        imp.scrolled_list.set_visible(false);
                        imp.scrolled_grid.set_visible(true);
                    }
                    ResultsLayout::ArticleList => {
                        grid_view.set_model(None::<&gtk::SelectionModel>);
                        if list_view.model().is_none() {
                            list_view.set_model(Some(selection));
                        }
                        imp.scrolled_grid.set_visible(false);
                        imp.scrolled_list.set_visible(true);
                    }
                }
            }
        }

        imp.paging.borrow_mut().finish_page(
            generation,
            results.next_offset,
            infos.len(),
            layout,
        );
        self.update_status();
    }

    fn apply_header_button(&self, button: Option<&tdlib::types::InlineQueryResultsButton>) {
        let imp = self.imp();
        match button {
            Some(button) => {
                let action = match &button.r#type {
                    tdlib::enums::InlineQueryResultsButtonType::StartBot(start) => {
                        HeaderAction::StartBot(start.parameter.clone())
                    }
                    tdlib::enums::InlineQueryResultsButtonType::WebApp(web_app) => {
                        HeaderAction::WebApp(web_app.url.clone())
                    }
                };
                imp.header_button.set_label(&button.text);
                imp.header_button.set_visible(true);
                imp.header_action.replace(Some(action));
            }
            None => {
                imp.header_button.set_visible(false);
                imp.header_action.replace(None);
            }
        }
    }

    fn is_same_chat_and_query(&self, target_chat_id: i64, query_gen: u64) -> bool {
        let imp = self.imp();
        imp.chat.upgrade().is_some_and(|c| c.id() == target_chat_id)
            && imp.paging.borrow().is_current(query_gen)
    }

    pub(super) fn on_header_button_clicked(&self) {
        let imp = self.imp();
        let Some(action) = imp.header_action.borrow().clone() else {
            return;
        };
        let Some(bot) = imp.active_bot.borrow().clone() else {
            return;
        };

        match action {
            HeaderAction::WebApp(url) => {
                self.emit_by_name::<()>("web-app-requested", &[&bot.user_id, &url]);
                self.dismiss();
            }
            HeaderAction::StartBot(parameter) => {
                let Some(chat) = imp.chat.upgrade() else {
                    return;
                };
                let target_chat_id = chat.id();
                let query_gen = imp.paging.borrow().current_generation();
                let session = chat.session_();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let bot_chat_id =
                            match session.create_private_chat(bot.user_id, false).await {
                                Ok(chat_id) => chat_id,
                                Err(e) => {
                                    if obj.is_same_chat_and_query(target_chat_id, query_gen) {
                                        log::warn!("Could not open bot chat: {e:?}");
                                        utils::show_toast(
                                            &obj,
                                            gettext("Could not open the bot chat"),
                                        );
                                    }
                                    return;
                                }
                            };

                        if !obj.is_same_chat_and_query(target_chat_id, query_gen) {
                            return;
                        }

                        if let Err(e) = session
                            .send_bot_start_message(bot.user_id, bot_chat_id, parameter)
                            .await
                        {
                            if obj.is_same_chat_and_query(target_chat_id, query_gen) {
                                log::warn!("Could not start bot: {e:?}");
                                utils::show_toast(&obj, gettext("Could not start the bot"));
                            }
                            return;
                        }

                        if !obj.is_same_chat_and_query(target_chat_id, query_gen) {
                            return;
                        }

                        obj.emit_by_name::<()>("open-bot-chat", &[&bot_chat_id]);
                        obj.dismiss();
                    }
                ));
            }
        }
    }

    pub(super) fn activate_item(&self, index: usize) {
        let imp = self.imp();
        if imp.sending.get() {
            return;
        }
        let Some(store) = imp.store.get() else {
            return;
        };
        let Ok(pos) = u32::try_from(index) else {
            return;
        };
        let Some(item) = store.item(pos).and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let (query_id, result_id) = {
            let entry = item.borrow::<InlineResultEntry>();
            (entry.inline_query_id, entry.info.id.clone())
        };
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        let target_chat_id = chat.id();
        let query_gen = imp.paging.borrow().current_generation();
        let topic = imp.topic.borrow().clone();
        let reply_to = imp.reply_to.get().map(|message_id| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
            })
        });

        imp.sending.set(true);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = chat
                    .send_inline_query_result_message(topic, reply_to, query_id, result_id)
                    .await;
                if !obj.is_same_chat_and_query(target_chat_id, query_gen) {
                    return;
                }
                obj.imp().sending.set(false);

                match result {
                    Ok(_) => {
                        obj.emit_by_name::<()>("result-sent", &[]);
                        obj.dismiss();
                    }
                    Err(e) => {
                        log::warn!("Could not send inline result: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }
}
