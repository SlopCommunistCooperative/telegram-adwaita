use std::collections::BTreeSet;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use crate::i18n::ngettext_f;
use crate::model;

/// Pure state machine for multi-message selection mode inside `ChatHistory`.
#[derive(Debug, Default)]
pub(crate) struct SelectionState {
    active: bool,
    selected_ids: BTreeSet<i64>,
}

impl SelectionState {
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn count(&self) -> usize {
        self.selected_ids.len()
    }

    pub(crate) fn is_selected(&self, message_id: i64) -> bool {
        self.active && self.selected_ids.contains(&message_id)
    }

    /// Enters selection mode (if not already active) and selects `initial_message_id`.
    pub(crate) fn enter(&mut self, initial_message_id: i64) {
        self.active = true;
        self.selected_ids.insert(initial_message_id);
    }

    /// Toggles `message_id`. Enters selection mode if inactive; auto-exits when the last
    /// selected message is unchecked. Returns `true` if `message_id` is now selected.
    pub(crate) fn toggle(&mut self, message_id: i64) -> bool {
        if !self.active {
            self.enter(message_id);
            return true;
        }

        if self.selected_ids.remove(&message_id) {
            if self.selected_ids.is_empty() {
                self.active = false;
            }
            false
        } else {
            self.selected_ids.insert(message_id);
            true
        }
    }

    /// Removes `message_id` (e.g. if deleted externally), exiting selection mode if none remain.
    pub(crate) fn remove(&mut self, message_id: i64) -> bool {
        let removed = self.selected_ids.remove(&message_id);
        if removed && self.selected_ids.is_empty() {
            self.active = false;
        }
        removed
    }

    /// Clears all selected message IDs and exits selection mode.
    pub(crate) fn clear(&mut self) {
        self.active = false;
        self.selected_ids.clear();
    }

    /// Returns all selected message IDs sorted ascending (oldest-first, matching Telegram).
    pub(crate) fn sorted_ids(&self) -> Vec<i64> {
        self.selected_ids.iter().copied().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BulkDeleteMode {
    Unavailable,
    SelfOnly,
    AlwaysRevoke,
    OptionalRevoke,
}

pub(crate) fn compute_bulk_delete_mode(
    is_own_chat: bool,
    is_supergroup_or_channel: bool,
    message_caps: &[(bool, bool, bool)],
) -> BulkDeleteMode {
    if message_caps.is_empty() {
        return BulkDeleteMode::Unavailable;
    }
    if is_own_chat {
        return BulkDeleteMode::AlwaysRevoke;
    }

    let fetched: Vec<&(bool, bool, bool)> = message_caps.iter().filter(|(f, _, _)| *f).collect();
    if is_supergroup_or_channel {
        if !fetched.is_empty() && fetched.iter().any(|(_, _, for_all)| !*for_all) {
            return BulkDeleteMode::Unavailable;
        }
        return BulkDeleteMode::AlwaysRevoke;
    }

    if fetched.is_empty() {
        return BulkDeleteMode::OptionalRevoke;
    }

    let all_can_self = fetched.iter().all(|(_, self_only, _)| *self_only);
    let all_can_revoke = fetched.iter().all(|(_, _, for_all)| *for_all);

    match (all_can_self, all_can_revoke) {
        (true, true) => BulkDeleteMode::OptionalRevoke,
        (false, true) => BulkDeleteMode::AlwaysRevoke,
        (true, false) => BulkDeleteMode::SelfOnly,
        (false, false) => BulkDeleteMode::Unavailable,
    }
}

pub(crate) fn format_copied_messages_text<S: AsRef<str>>(texts: &[S]) -> Option<String> {
    let non_empty: Vec<&str> = texts
        .iter()
        .map(AsRef::as_ref)
        .filter(|t| !t.is_empty())
        .collect();
    if non_empty.is_empty() {
        None
    } else {
        Some(non_empty.join("\n\n"))
    }
}

pub(super) fn extract_selectable_message_id(item: Option<&glib::Object>) -> Option<i64> {
    let item = item?.downcast_ref::<model::ChatHistoryItem>()?;
    match item.type_() {
        model::ChatHistoryItemType::Message(message) => Some(message.id()),
        model::ChatHistoryItemType::Album(messages) => messages.first().map(|m| m.id()),
        model::ChatHistoryItemType::DayDivider(_) => None,
    }
}

impl super::ChatHistory {
    pub(super) fn setup_selection_controls(&self) {
        let key_controller = gtk::EventControllerKey::new();
        key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    if let Some(bar) = obj.imp().inline_results_bar.get() {
                        if bar.is_revealed() {
                            bar.dismiss();
                            return glib::Propagation::Stop;
                        }
                    }
                    if obj.is_selection_mode() {
                        obj.clear_selection();
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            }
        ));
        self.add_controller(key_controller);

        self.sync_selection_ui();
    }

    pub(crate) fn is_selection_mode(&self) -> bool {
        self.imp().selection_mode.get()
    }

    pub(crate) fn is_message_selected(&self, message_id: i64) -> bool {
        self.imp().selection_state.borrow().is_selected(message_id)
    }

    pub(crate) fn selected_message_ids_sorted(&self) -> Vec<i64> {
        self.imp().selection_state.borrow().sorted_ids()
    }

    pub(crate) fn enter_selection_mode(&self, initial_message_id: i64) {
        self.imp()
            .selection_state
            .borrow_mut()
            .enter(initial_message_id);
        self.sync_selection_ui();
    }

    pub(crate) fn toggle_message_selection(&self, message_id: i64) {
        self.imp().selection_state.borrow_mut().toggle(message_id);
        self.sync_selection_ui_for_message(Some(message_id));
    }

    pub(crate) fn clear_selection(&self) {
        let was_active = self.imp().selection_state.borrow().is_active();
        let had_items = self.imp().selection_state.borrow().count() > 0;
        if !was_active && !had_items {
            return;
        }
        self.imp().selection_state.borrow_mut().clear();
        self.sync_selection_ui();
    }

    pub(super) fn sync_selection_ui(&self) {
        self.sync_selection_ui_for_message(None);
    }

    fn sync_selection_ui_for_message(&self, target_message_id: Option<i64>) {
        let imp = self.imp();
        let (is_active, count) = {
            let state = imp.selection_state.borrow();
            (state.is_active(), state.count())
        };

        let mode_changed = imp.selection_mode.replace(is_active) != is_active;
        if mode_changed {
            self.notify("selection-mode");
        }

        let label_text = if count > 0 {
            ngettext_f(
                "{count} selected",
                "{count} selected",
                count as u32,
                &[("count", &count.to_string())],
            )
        } else {
            String::new()
        };
        imp.selection_count_label.set_text(&label_text);

        let has_selection = is_active && count > 0;
        self.action_set_enabled("chat-history.clear-selection", is_active);
        self.action_set_enabled("chat-history.forward-selected", has_selection);
        self.action_set_enabled("chat-history.copy-selected", has_selection);
        self.action_set_enabled(
            "chat-history.delete-selected",
            has_selection && !imp.is_deleting_selected.get(),
        );

        let target = if mode_changed {
            None
        } else {
            target_message_id
        };
        self.refresh_row_selection_visuals(target);
    }

    pub(super) fn sync_list_item_selection(&self, list_item: &gtk::ListItem) {
        let Some(container) = list_item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        let check_button = container.first_child().and_downcast::<gtk::CheckButton>();
        let is_selection_mode = self.is_selection_mode();
        let message_id = extract_selectable_message_id(list_item.item().as_ref());

        if let (true, Some(message_id)) = (is_selection_mode, message_id) {
            let selected = self.is_message_selected(message_id);
            if let Some(check) = check_button {
                if !check.is_visible() {
                    check.set_visible(true);
                }
                if check.is_active() != selected {
                    check.set_active(selected);
                }
            }
            if selected {
                if !container.has_css_class("selected-message") {
                    container.add_css_class("selected-message");
                }
            } else if container.has_css_class("selected-message") {
                container.remove_css_class("selected-message");
            }
        } else {
            if let Some(check) = check_button {
                if check.is_visible() {
                    check.set_visible(false);
                }
                if check.is_active() {
                    check.set_active(false);
                }
            }
            if container.has_css_class("selected-message") {
                container.remove_css_class("selected-message");
            }
        }
    }

    fn refresh_row_selection_visuals(&self, target_message_id: Option<i64>) {
        let live_items: Vec<gtk::ListItem> = {
            let mut items = self.imp().list_items.borrow_mut();
            let mut live = Vec::with_capacity(if target_message_id.is_some() {
                1
            } else {
                items.len()
            });
            items.retain(|weak| {
                if let Some(item) = weak.upgrade() {
                    let matches = target_message_id.is_none_or(|target_id| {
                        extract_selectable_message_id(item.item().as_ref()) == Some(target_id)
                    });
                    if matches {
                        live.push(item);
                    }
                    true
                } else {
                    false
                }
            });
            live
        };

        for list_item in &live_items {
            self.sync_list_item_selection(list_item);
        }
    }

    pub(super) fn collect_selected_messages_ascending(&self) -> Vec<model::Message> {
        let selected_ids: BTreeSet<i64> = self
            .selected_message_ids_sorted()
            .into_iter()
            .collect();
        if selected_ids.is_empty() {
            return Vec::new();
        }

        let Some(model) = self.imp().model.borrow().as_ref().cloned() else {
            return Vec::new();
        };

        let mut messages = Vec::with_capacity(selected_ids.len());
        let n_items = model.n_items();
        for pos in 0..n_items {
            if let Some(item) = model.item(pos).and_downcast::<model::ChatHistoryItem>() {
                match item.type_() {
                    model::ChatHistoryItemType::Message(msg) => {
                        if selected_ids.contains(&msg.id()) {
                            messages.push(msg.clone());
                        }
                    }
                    model::ChatHistoryItemType::Album(album_msgs) => {
                        if album_msgs.iter().any(|m| selected_ids.contains(&m.id())) {
                            messages.extend(album_msgs.iter().cloned());
                        }
                    }
                    model::ChatHistoryItemType::DayDivider(_) => {}
                }
            }
        }
        messages.sort_unstable_by_key(|m| m.id());
        messages
    }

    pub(super) fn prune_deleted_selected_messages(&self, model: &model::ChatHistoryModel) {
        if !self.is_selection_mode() {
            return;
        }
        let ids = self.selected_message_ids_sorted();
        let mut changed = false;
        for id in ids {
            if model.find_position_by_message_id(id).is_none()
                && self.imp().selection_state.borrow_mut().remove(id)
            {
                changed = true;
            }
        }
        if changed {
            self.sync_selection_ui();
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn selection_enter_toggle_and_auto_exit() {
        let mut state = SelectionState::default();
        assert!(!state.is_active());
        assert_eq!(state.count(), 0);
        assert!(!state.is_selected(10));

        state.enter(42);
        assert!(state.is_active());
        assert_eq!(state.count(), 1);
        assert!(state.is_selected(42));
        assert!(!state.is_selected(10));

        assert!(state.toggle(100));
        assert!(state.toggle(15));
        assert_eq!(state.count(), 3);
        assert_eq!(state.sorted_ids(), vec![15, 42, 100]);

        assert!(!state.toggle(42));
        assert!(state.is_active());
        assert!(!state.is_selected(42));
        assert_eq!(state.sorted_ids(), vec![15, 100]);

        assert!(!state.toggle(15));
        assert!(state.is_active());
        assert_eq!(state.sorted_ids(), vec![100]);

        assert!(!state.toggle(100));
        assert!(!state.is_active());
        assert_eq!(state.count(), 0);
        assert!(state.sorted_ids().is_empty());
    }

    #[test]
    fn selection_toggle_from_inactive_enters_mode() {
        let mut state = SelectionState::default();
        assert!(state.toggle(77));
        assert!(state.is_active());
        assert!(state.is_selected(77));
        assert_eq!(state.sorted_ids(), vec![77]);
    }

    #[test]
    fn selection_explicit_clear_exits_mode_and_empties_ids() {
        let mut state = SelectionState::default();
        state.enter(30);
        state.toggle(10);
        state.toggle(20);
        assert_eq!(state.sorted_ids(), vec![10, 20, 30]);

        state.clear();
        assert!(!state.is_active());
        assert_eq!(state.count(), 0);
        assert!(!state.is_selected(10));
        assert!(state.sorted_ids().is_empty());
    }

    #[test]
    fn selection_remove_exits_when_last_deleted() {
        let mut state = SelectionState::default();
        state.enter(5);
        state.toggle(9);
        assert!(!state.remove(999));
        assert_eq!(state.count(), 2);

        assert!(state.remove(5));
        assert!(state.is_active());
        assert_eq!(state.sorted_ids(), vec![9]);

        assert!(state.remove(9));
        assert!(!state.is_active());
        assert!(state.sorted_ids().is_empty());
    }

    #[test]
    fn selection_sorted_ids_are_strictly_ascending_oldest_first() {
        let mut state = SelectionState::default();
        for id in [500, 10, 300, 10, 200, 400] {
            state.enter(id);
        }
        assert_eq!(state.sorted_ids(), vec![10, 200, 300, 400, 500]);
    }

    #[test]
    fn copied_messages_text_joins_non_empty_in_order() {
        assert_eq!(format_copied_messages_text::<&str>(&[]), None);
        assert_eq!(format_copied_messages_text(&["", ""]), None);
        assert_eq!(
            format_copied_messages_text(&["Hello"]),
            Some("Hello".to_string())
        );
        assert_eq!(
            format_copied_messages_text(&["First", "", "Second", "Third"]),
            Some("First\n\nSecond\n\nThird".to_string())
        );
    }

    #[test]
    fn bulk_delete_mode_handles_chat_types_and_capabilities() {
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[]),
            BulkDeleteMode::Unavailable
        );
        assert_eq!(
            compute_bulk_delete_mode(true, false, &[(true, true, false)]),
            BulkDeleteMode::AlwaysRevoke
        );
        assert_eq!(
            compute_bulk_delete_mode(false, true, &[(true, false, true), (true, false, true)]),
            BulkDeleteMode::AlwaysRevoke
        );
        assert_eq!(
            compute_bulk_delete_mode(false, true, &[(true, false, true), (true, false, false)]),
            BulkDeleteMode::Unavailable
        );
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, true, true), (true, true, true)]),
            BulkDeleteMode::OptionalRevoke
        );
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, true, true), (true, true, false)]),
            BulkDeleteMode::SelfOnly
        );
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, false, false)]),
            BulkDeleteMode::Unavailable
        );
    }
}
