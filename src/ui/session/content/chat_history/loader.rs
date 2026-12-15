use std::time::Duration;

use adw::subclass::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use super::reversed_list_model::ReversedListModel;
use crate::model;
use crate::utils;

impl super::ChatHistory {
    pub(crate) fn jump_to_message(&self, message_id: i64) {
        let imp = self.imp();

        // Cancel any active bottom auto-scroll so it never fights the jump.
        if let Some(tick) = imp.bottom_settle_tick.take() {
            tick.remove();
        }
        imp.bottom_settle_frames.set(0);
        imp.is_auto_scrolling.set(false);
        self.set_sticky(false);

        if self.try_scroll_to_message_id(message_id) {
            self.schedule_jump_settle(message_id, 4);
            return;
        }

        let Some(model) = imp.model.borrow().as_ref().cloned() else {
            return;
        };
        let gen = imp.history_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            model,
            async move {
                obj.imp().is_loading_messages.set(true);

                // Go straight to `load_around_message` instead of prepending pages of older
                // history, retrying briefly if scroll pagination currently holds the lock.
                let mut loaded = false;
                for attempt in 0..4 {
                    if obj.imp().history_generation.get() != gen {
                        return;
                    }
                    match model.load_around_message(message_id).await {
                        Ok(true) => {
                            loaded = true;
                            break;
                        }
                        Ok(false) => break,
                        Err(model::ChatHistoryError::AlreadyLoading) if attempt < 3 => {
                            glib::timeout_future(Duration::from_millis(90)).await;
                        }
                        Err(e) => {
                            log::warn!("Couldn't load around message {message_id}: {e}");
                            break;
                        }
                    }
                }

                if obj.imp().history_generation.get() != gen {
                    return;
                }

                if loaded {
                    obj.imp().has_more_older.set(true);
                    obj.set_sticky(false);
                    obj.try_scroll_to_message_id(message_id);
                    obj.schedule_jump_settle(message_id, 6);
                }

                obj.imp().is_loading_messages.set(false);
            }
        ));
    }

    fn try_scroll_to_message_id(&self, message_id: i64) -> bool {
        let imp = self.imp();
        let Some(model) = imp.model.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(model_pos) = model.find_position_by_message_id(message_id) else {
            return false;
        };
        let model_len = model.n_items();
        if model_len == 0 {
            return false;
        }
        // In channels, `list_view_model` is `[sponsored..., model...]`, so after reversing,
        // `model[model_pos]` lands at `model_len - 1 - model_pos` regardless of sponsored count.
        let reversed_pos = model_len.saturating_sub(1).saturating_sub(model_pos);
        self.set_sticky(false);
        imp.list_view
            .scroll_to(reversed_pos, gtk::ListScrollFlags::NONE, None);
        true
    }

    /// Re-applies `scroll_to` across several GTK frame-clock ticks so `GtkListView` settles
    /// accurately on variable-height rows (photos/albums) and pulses `.jump-highlight`.
    fn schedule_jump_settle(&self, message_id: i64, frames: u8) {
        let imp = self.imp();
        if let Some(old) = imp.jump_settle_tick.take() {
            old.remove();
        }
        let gen = imp.history_generation.get();
        let remaining = std::rc::Rc::new(std::cell::Cell::new(frames));
        let tick_id = imp.list_view.add_tick_callback(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |_, _| {
                if obj.imp().history_generation.get() != gen {
                    obj.imp().jump_settle_tick.replace(None);
                    return glib::ControlFlow::Break;
                }
                obj.try_scroll_to_message_id(message_id);
                let left = remaining.get();
                if left <= 1 {
                    obj.imp().jump_settle_tick.replace(None);
                    obj.highlight_jumped_message(message_id);
                    glib::ControlFlow::Break
                } else {
                    remaining.set(left - 1);
                    glib::ControlFlow::Continue
                }
            }
        ));
        imp.jump_settle_tick.replace(Some(tick_id));
    }

    fn highlight_jumped_message(&self, message_id: i64) {
        let imp = self.imp();
        if let Some(old_timer) = imp.jump_highlight_timer.take() {
            old_timer.remove();
        }

        let mut target_container: Option<gtk::Box> = None;
        for weak in imp.list_items.borrow().iter() {
            let Some(li) = weak.upgrade() else {
                continue;
            };
            let Some(container) = li.child().and_downcast::<gtk::Box>() else {
                continue;
            };
            if container.has_css_class("jump-highlight") {
                container.remove_css_class("jump-highlight");
            }
            let matches = li
                .item()
                .and_downcast::<model::ChatHistoryItem>()
                .is_some_and(|item| match item.type_() {
                    model::ChatHistoryItemType::Message(m) => m.id() == message_id,
                    model::ChatHistoryItemType::Album(msgs) => {
                        msgs.iter().any(|m| m.id() == message_id)
                    }
                    model::ChatHistoryItemType::DayDivider(_) => false,
                });
            if matches {
                container.add_css_class("jump-highlight");
                target_container = Some(container);
            }
        }

        if let Some(container) = target_container {
            let timer = glib::timeout_add_local_once(
                Duration::from_millis(1400),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    container,
                    move || {
                        obj.imp().jump_highlight_timer.take();
                        if container.has_css_class("jump-highlight") {
                            container.remove_css_class("jump-highlight");
                        }
                    }
                ),
            );
            imp.jump_highlight_timer.replace(Some(timer));
        }
    }

    pub(super) fn load_history_for_chat(&self, chat: &model::Chat, topic_id: Option<i32>) {
        let imp = self.imp();
        let gen = imp.history_generation.get().wrapping_add(1);
        imp.history_generation.set(gen);
        imp.is_loading_messages.set(false);
        imp.has_more_older.set(true);
        imp.last_upper.set(0.0);
        imp.last_scroll_value.set(0.0);

        let model = model::ChatHistoryModel::new_with_topic(chat, topic_id);
        model.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |model, _, removed, _| {
                if removed > 0 {
                    obj.prune_deleted_selected_messages(model);
                }
            }
        ));

        let list_view_model: gio::ListModel = if topic_id.is_none()
            && matches!(chat.chat_type(), model::ChatType::Supergroup(supergroup) if supergroup.is_channel())
        {
            let list = gio::ListStore::new::<gio::ListModel>();
            let sponsored_message_list = gio::ListStore::new::<model::SponsoredMessage>();
            list.append(&sponsored_message_list);
            self.request_sponsored_message(chat, &sponsored_message_list);
            list.append(&model);
            gtk::FlattenListModel::new(Some(list)).upcast()
        } else {
            model.clone().upcast()
        };

        self.set_sticky(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            model,
            async move {
                let imp = obj.imp();

                imp.is_loading_messages.set(true);

                let scrollbar = imp.scrolled_window.vscrollbar();
                scrollbar.set_visible(false);

                for _ in 0..3 {
                    let result = model.load_older_messages(40).await;
                    if imp.history_generation.get() != gen {
                        return;
                    }
                    match result {
                        Ok(can_load_more) => {
                            if !can_load_more {
                                imp.has_more_older.set(false);
                                break;
                            }
                            if let Some(adj) = imp.list_view.vadjustment() {
                                if adj.upper() > adj.page_size() * 1.5 && model.n_items() >= 30 {
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!("Couldn't load initial history messages: {}", e);
                            break;
                        }
                    }
                }

                scrollbar.set_visible(true);

                imp.is_loading_messages.set(false);
                obj.set_sticky(true);
                obj.scroll_down();

                glib::idle_add_local_once(clone!(
                    #[weak]
                    obj,
                    move || {
                        if obj.imp().history_generation.get() == gen && obj.sticky() {
                            obj.scroll_down();
                        }
                    }
                ));

                obj.flush_view_messages();
            }
        ));

        let reversed_model = ReversedListModel::new(&list_view_model);
        let selection = gtk::NoSelection::new(Some(reversed_model.clone()));
        imp.list_view.set_model(Some(&selection));
        self.connect_reversed_model_scroll(&reversed_model, gen);

        imp.model.replace(Some(model));
    }

    fn request_sponsored_message(&self, chat: &model::Chat, list: &gio::ListStore) {
        utils::spawn(clone!(
            #[weak]
            chat,
            #[weak]
            list,
            async move {
                match model::SponsoredMessage::request(&chat).await {
                    Ok(sponsored_message) => {
                        if let Some(sponsored_message) = sponsored_message {
                            list.append(&sponsored_message);
                        }
                    }
                    Err(e) => {
                        if e.code != 404 {
                            log::warn!("Failed to request a SponsoredMessage: {:?}", e);
                        }
                    }
                }
            }
        ));
    }

    pub(crate) fn add_to_viewed_message_ids(&self, message_id: i64) {
        let imp = self.imp();
        if imp.viewed_message_ids.borrow_mut().insert(message_id)
            && !imp.reported_viewed_message_ids.borrow().contains(&message_id)
        {
            imp.viewed_message_ids_changed.set(true);
            self.schedule_view_messages();
        }
    }

    pub(crate) fn remove_from_viewed_message_ids(&self, message_id: i64) {
        self.imp()
            .viewed_message_ids
            .borrow_mut()
            .remove(&message_id);
    }

    pub(crate) fn schedule_view_messages(&self) {
        let imp = self.imp();
        if !imp.viewed_message_ids_changed.get() || imp.view_messages_timer.borrow().is_some() {
            return;
        }

        let source_id = glib::timeout_add_local_once(
            Duration::from_millis(400),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().view_messages_timer.replace(None);
                    obj.flush_view_messages();
                }
            ),
        );
        imp.view_messages_timer.replace(Some(source_id));
    }

    pub(crate) fn flush_view_messages(&self) {
        let imp = self.imp();
        if let Some(source_id) = imp.view_messages_timer.take() {
            source_id.remove();
        }

        if imp.viewed_message_ids_changed.replace(false) {
            let Some(chat) = self.chat() else {
                return;
            };
            let viewed_message_ids: Vec<i64> = {
                let viewed = imp.viewed_message_ids.borrow();
                let mut reported = imp.reported_viewed_message_ids.borrow_mut();
                if reported.len() > 2000 {
                    reported.retain(|id| viewed.contains(id));
                }
                viewed
                    .iter()
                    .copied()
                    .filter(|id| reported.insert(*id))
                    .collect()
            };
            if viewed_message_ids.is_empty() {
                return;
            }

            let chat_id = chat.id();
            let client_id = chat.session_().client_().id();

            utils::spawn(async move {
                if let Err(e) = model::Chat::mark_messages_viewed_for_client(
                    client_id,
                    chat_id,
                    viewed_message_ids,
                    true,
                )
                .await
                {
                    log::warn!("Failed to mark messages as viewed: {e:?}");
                }
            });
        }
    }
}
