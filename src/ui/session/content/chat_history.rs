use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::expressions;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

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

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/chat_history.ui")]
    pub(crate) struct ChatHistory {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) model: RefCell<Option<model::ChatHistoryModel>>,
        pub(super) message_menu: OnceCell<gtk::PopoverMenu>,
        pub(super) is_auto_scrolling: Cell<bool>,
        pub(super) is_loading_messages: Cell<bool>,
        pub(super) history_generation: Cell<u64>,
        pub(super) last_upper: Cell<f64>,
        pub(super) prepend_anchor_upper: Cell<Option<f64>>,
        pub(super) sticky: Cell<bool>,
        pub(super) viewed_message_ids: RefCell<HashSet<i64>>,
        pub(super) reported_viewed_message_ids: RefCell<HashSet<i64>>,
        pub(super) viewed_message_ids_changed: Cell<bool>,
        pub(super) view_messages_timer: RefCell<Option<glib::SourceId>>,
        pub(super) selection_mode: Cell<bool>,
        pub(super) selection_state: RefCell<SelectionState>,
        pub(super) is_deleting_selected: Cell<bool>,
        pub(super) list_items: RefCell<Vec<glib::WeakRef<gtk::ListItem>>>,
        pub(super) active_topic_id: Cell<Option<i32>>,
        pub(super) search_bar: OnceCell<ui::ChatSearchBar>,
        pub(super) pinned_bar: OnceCell<ui::PinnedMessageBar>,
        pub(super) forum_topics_bar: OnceCell<ui::ForumTopicsBar>,
        pub(super) inline_results_bar: OnceCell<ui::InlineResultsBar>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) search_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) top_bars_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) side_bars_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) bottom_bars_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) background: TemplateChild<ui::Background>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) selection_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) chat_action_bar: TemplateChild<ui::ChatActionBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistory {
        const NAME: &'static str = "PaplChatHistory";
        type Type = super::ChatHistory;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("chat-history.view-info", None, move |widget, _, _| {
                widget.open_info_dialog();
            });
            klass.install_action("chat-history.toggle-search", None, move |widget, _, _| {
                widget.toggle_search();
            });
            klass.install_action("chat-history.refresh-pinned", None, move |widget, _, _| {
                if let Some(bar) = widget.imp().pinned_bar.get() {
                    bar.refresh();
                }
            });
            klass.add_binding_action(
                gdk::Key::f,
                gdk::ModifierType::CONTROL_MASK,
                "chat-history.toggle-search",
            );
            klass.install_action("chat-history.scroll-down", None, move |widget, _, _| {
                widget.handle_scroll_down();
            });
            klass.install_action("chat-history.scroll-to-mention", None, move |widget, _, _| {
                widget.scroll_to_mention();
            });
            klass.install_action(
                "chat-history.reply",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    if let Some(message_id) = variant.and_then(|v| v.get::<i64>()) {
                        widget.imp().chat_action_bar.reply_to_message_id(message_id);
                        if let Some(bar) = widget.imp().inline_results_bar.get() {
                            bar.set_reply_to_message_id(Some(message_id));
                        }
                    }
                },
            );
            klass.install_action(
                "chat-history.edit",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    if let Some(message_id) = variant.and_then(|v| v.get::<i64>()) {
                        widget.imp().chat_action_bar.edit_message_id(message_id);
                    }
                },
            );
            klass.install_action(
                "chat-history.select-message",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    if let Some(message_id) = variant.and_then(|v| v.get::<i64>()) {
                        widget.enter_selection_mode(message_id);
                    }
                },
            );
            klass.install_action(
                "chat-history.clear-selection",
                None,
                move |widget, _, _| {
                    widget.clear_selection();
                },
            );
            klass.install_action(
                "chat-history.forward-selected",
                None,
                move |widget, _, _| {
                    widget.forward_selected();
                },
            );
            klass.install_action(
                "chat-history.copy-selected",
                None,
                move |widget, _, _| {
                    widget.copy_selected();
                },
            );
            klass.install_action_async(
                "chat-history.delete-selected",
                None,
                |widget, _, _| async move {
                    widget.delete_selected().await;
                },
            );
            klass.install_action_async(
                "chat-history.leave-chat",
                None,
                |widget, _, _| async move {
                    widget.show_leave_chat_dialog().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatHistory {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("sticky")
                        .read_only()
                        .build(),
                    glib::ParamSpecBoolean::builder("selection-mode")
                        .read_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "chat" => {
                    let chat = value.get().unwrap();
                    obj.set_chat(chat);
                }
                "sticky" => obj.set_sticky(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "sticky" => obj.sticky().to_value(),
                "selection-mode" => obj.is_selection_mode().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.setup_expressions();
            obj.setup_list_factory();
            obj.setup_top_bars();
            obj.setup_selection_controls();

            let adj = self.list_view.vadjustment().unwrap();
            adj.connect_value_changed(clone!(#[weak] obj, move |adj| {
                obj.schedule_view_messages();

                let imp = obj.imp();

                if imp.is_loading_messages.get() {
                    return;
                }

                let at_bottom = adj.value() + adj.page_size() >= adj.upper() - 1.0;

                if imp.is_auto_scrolling.get() {
                    if at_bottom {
                        imp.is_auto_scrolling.set(false);
                        obj.set_sticky(true);
                    }
                } else {
                    obj.set_sticky(at_bottom);

                    if adj.value() >= adj.page_size() * 2.5 && adj.upper() > adj.page_size() * 2.5 {
                        return;
                    }

                    if let Some(model) = imp.model.borrow().as_ref().cloned() {
                        let gen = imp.history_generation.get();
                        let prev_items = model.n_items();
                        imp.prepend_anchor_upper.set(Some(adj.upper()));
                        imp.is_loading_messages.set(true);

                        utils::spawn(clone!(#[weak] obj, #[weak] model, async move {
                            let result = model.load_older_messages(40).await;
                            let imp = obj.imp();
                            if imp.history_generation.get() != gen {
                                return;
                            }
                            match result {
                                Ok(true) => {
                                    if model.n_items() <= prev_items {
                                        imp.prepend_anchor_upper.set(None);
                                    }
                                }
                                Ok(false) | Err(model::ChatHistoryError::AlreadyLoading) => {
                                    imp.prepend_anchor_upper.set(None);
                                }
                                Err(model::ChatHistoryError::Tdlib(e)) => {
                                    log::warn!("Couldn't load more chat messages: {:?}", e);
                                    imp.prepend_anchor_upper.set(None);
                                }
                            }
                            imp.is_loading_messages.set(false);
                        }));
                    }
                }
            }));

            adj.connect_upper_notify(clone!(#[weak] obj, move |adj| {
                let imp = obj.imp();
                let new_upper = adj.upper();
                let old_upper = imp.last_upper.replace(new_upper);

                if obj.sticky() || imp.is_auto_scrolling.get() {
                    imp.prepend_anchor_upper.set(None);
                    let target = (new_upper - adj.page_size()).max(0.0);
                    adj.set_value(target);
                } else if let Some(anchor_upper) = imp.prepend_anchor_upper.get() {
                    if anchor_upper > 0.0 && new_upper > anchor_upper {
                        imp.prepend_anchor_upper.set(None);
                        let base_upper = old_upper.max(anchor_upper);
                        let delta = new_upper - base_upper;
                        if delta > 0.0 {
                            adj.set_value(adj.value() + delta);
                        }
                    }
                }
            }));
        }

        fn dispose(&self) {
            self.obj().flush_view_messages();
        }
    }

    impl WidgetImpl for ChatHistory {
        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            let obj = self.obj();

            if obj.direction() == previous_direction {
                return;
            }

            if let Some(menu) = self.message_menu.get() {
                menu.set_halign(if obj.direction() == gtk::TextDirection::Rtl {
                    gtk::Align::End
                } else {
                    gtk::Align::Start
                });
            }
        }
    }

    impl BinImpl for ChatHistory {}
}

glib::wrapper! {
    pub(crate) struct ChatHistory(ObjectSubclass<imp::ChatHistory>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatHistory {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_expressions(&self) {
        let chat_expression = Self::this_expression("chat");

        // Chat title
        expressions::chat_display_name(&chat_expression).bind(
            &*self.imp().window_title,
            "title",
            Some(self),
        );
    }

    fn setup_list_factory(&self) {
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs to be a GtkListItem");
                list_item.set_activatable(false);

                let container = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .spacing(8)
                    .css_classes(["chat-history-item-container"])
                    .build();

                let check_button = gtk::CheckButton::builder()
                    .valign(gtk::Align::Center)
                    .visible(false)
                    .can_focus(false)
                    .can_target(false)
                    .css_classes(["selection-mode"])
                    .build();

                let row = ui::ChatHistoryRow::new();
                row.set_hexpand(true);

                container.append(&check_button);
                container.append(&row);

                let click = gtk::GestureClick::builder()
                    .button(1)
                    .propagation_phase(gtk::PropagationPhase::Capture)
                    .build();

                click.connect_pressed(clone!(
                    #[weak]
                    obj,
                    #[weak]
                    list_item,
                    move |gesture, _, _, _| {
                        let Some(_) = extract_selectable_message_id(list_item.item().as_ref()) else {
                            gesture.set_state(gtk::EventSequenceState::Denied);
                            return;
                        };
                        let ctrl_held = gesture
                            .current_event_state()
                            .contains(gdk::ModifierType::CONTROL_MASK);
                        if obj.is_selection_mode() || ctrl_held {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                        } else {
                            gesture.set_state(gtk::EventSequenceState::Denied);
                        }
                    }
                ));

                click.connect_released(clone!(
                    #[weak]
                    obj,
                    #[weak]
                    list_item,
                    move |gesture, _, _, _| {
                        let Some(message_id) =
                            extract_selectable_message_id(list_item.item().as_ref())
                        else {
                            return;
                        };
                        let ctrl_held = gesture
                            .current_event_state()
                            .contains(gdk::ModifierType::CONTROL_MASK);
                        if obj.is_selection_mode() {
                            obj.toggle_message_selection(message_id);
                        } else if ctrl_held {
                            obj.enter_selection_mode(message_id);
                        }
                    }
                ));

                container.add_controller(click);
                list_item.set_child(Some(&container));

                let mut items = obj.imp().list_items.borrow_mut();
                items.retain(|w| w.upgrade().is_some());
                items.push(list_item.downgrade());
            }
        ));

        factory.connect_bind(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs to be a GtkListItem");
                if let Some(row) = list_item_history_row(list_item) {
                    row.set_item(list_item.item());
                }
                obj.sync_list_item_selection(list_item);
            }
        ));

        factory.connect_unbind(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            if let Some(container) = list_item.child().and_downcast::<gtk::Box>() {
                container.remove_css_class("selected-message");
                if let Some(check) = container.first_child().and_downcast::<gtk::CheckButton>() {
                    check.set_visible(false);
                    check.set_active(false);
                }
            }
            if let Some(row) = list_item_history_row(list_item) {
                row.unbind();
            }
        });

        self.imp().list_view.set_factory(Some(&factory));
    }

    fn setup_selection_controls(&self) {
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

    fn sync_selection_ui(&self) {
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

    fn sync_list_item_selection(&self, list_item: &gtk::ListItem) {
        let Some(container) = list_item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        let check_button = container.first_child().and_downcast::<gtk::CheckButton>();
        let is_selection_mode = self.is_selection_mode();
        let message_id = extract_selectable_message_id(list_item.item().as_ref());

        if let (true, Some(message_id)) = (is_selection_mode, message_id) {
            let selected = self.is_message_selected(message_id);
            if let Some(check) = check_button {
                check.set_visible(true);
                check.set_active(selected);
            }
            if selected {
                container.add_css_class("selected-message");
            } else {
                container.remove_css_class("selected-message");
            }
        } else {
            if let Some(check) = check_button {
                check.set_visible(false);
                check.set_active(false);
            }
            container.remove_css_class("selected-message");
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

    fn collect_selected_messages_ascending(&self) -> Vec<model::Message> {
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

    fn prune_deleted_selected_messages(&self, model: &model::ChatHistoryModel) {
        if !self.is_selection_mode() {
            return;
        }
        let ids = self.selected_message_ids_sorted();
        let mut changed = false;
        for id in ids {
            if model.find_position_by_message_id(id).is_none()
                && self.imp().selection_state.borrow_mut().remove(id) {
                    changed = true;
                }
        }
        if changed {
            self.sync_selection_ui();
        }
    }

    fn forward_selected(&self) {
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

    fn copy_selected(&self) {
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

    async fn delete_selected(&self) {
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

        // Verify the active chat hasn't changed while fetching properties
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

    fn open_info_dialog(&self) {
        if let Some(chat) = self.chat() {
            ui::ChatInfoWindow::new(&self.parent_window(), &chat).present();
        }
    }

    fn setup_top_bars(&self) {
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

    fn toggle_search(&self) {
        if let Some(search_bar) = self.imp().search_bar.get() {
            search_bar.toggle_search_mode();
        }
    }

    fn set_active_topic(&self, topic_id: Option<i32>) {
        let imp = self.imp();
        if imp.active_topic_id.get() == topic_id {
            return;
        }
        imp.history_generation
            .set(imp.history_generation.get().wrapping_add(1));
        imp.is_loading_messages.set(false);
        imp.prepend_anchor_upper.set(None);
        self.clear_selection();
        imp.active_topic_id.set(topic_id);
        let message_topic = ui::message_topic_from_id(topic_id);
        if let Some(bar) = imp.pinned_bar.get() {
            bar.set_topic_id(message_topic.clone());
        }
        if let Some(bar) = imp.search_bar.get() {
            bar.set_topic_id(message_topic.clone());
        }
        if let Some(bar) = imp.inline_results_bar.get() {
            bar.set_topic_id(message_topic.clone());
        }
        imp.chat_action_bar.set_topic_id(message_topic);

        if let Some(chat) = self.chat() {
            self.load_history_for_chat(&chat, topic_id);
        }
    }

    pub(crate) fn jump_to_message(&self, message_id: i64) {
        let imp = self.imp();
        if self.try_scroll_to_message_id(message_id) {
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
                for _ in 0..5 {
                    let result = model.load_older_messages(50).await;
                    if obj.imp().history_generation.get() != gen {
                        return;
                    }
                    match result {
                        Ok(true) => {
                            if obj.try_scroll_to_message_id(message_id) {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                if obj.imp().history_generation.get() == gen {
                    obj.imp().is_loading_messages.set(false);
                }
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
        imp.list_view.scroll_to(
            reversed_pos,
            gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
            None,
        );
        true
    }

    fn load_history_for_chat(&self, chat: &model::Chat, topic_id: Option<i32>) {
        let imp = self.imp();
        let gen = imp.history_generation.get().wrapping_add(1);
        imp.history_generation.set(gen);
        imp.is_loading_messages.set(false);
        imp.prepend_anchor_upper.set(None);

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

        // Request sponsored message, if needed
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

        imp.last_upper.set(0.0);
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
                                break;
                            }
                            let adj = imp.list_view.vadjustment().unwrap();
                            if adj.upper() > adj.page_size() * 1.5 && model.n_items() >= 30 {
                                break;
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

        let reversed_model = reversed_list_model::ReversedListModel::new(&list_view_model);
        let selection = gtk::NoSelection::new(Some(reversed_model));
        imp.list_view.set_model(Some(&selection));

        imp.model.replace(Some(model));
    }

    async fn show_leave_chat_dialog(&self) {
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
                match tdlib::functions::leave_chat(chat.id(), chat.session_().client_().id()).await
                {
                    Ok(_) => {
                        // Unselect recently left chat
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

    fn request_sponsored_message(&self, chat: &model::Chat, list: &gio::ListStore) {
        utils::spawn(clone!(#[weak] chat, #[weak] list, async move {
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
        }));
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

    pub(crate) fn message_menu(&self) -> &gtk::PopoverMenu {
        self.imp().message_menu.get_or_init(|| {
            let menu = gtk::Builder::from_resource(
                "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_menu.ui",
            )
            .object::<gtk::PopoverMenu>("menu")
            .unwrap();

            menu.set_halign(if self.direction() == gtk::TextDirection::Rtl {
                gtk::Align::End
            } else {
                gtk::Align::Start
            });

            menu
        })
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().chat_action_bar.handle_paste_action();
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if chat == old_chat.as_ref() {
            return;
        }

        self.clear_selection();
        let imp = self.imp();

        if old_chat.is_some() {
            self.flush_view_messages();
        }

        if let Some(source_id) = imp.view_messages_timer.take() {
            source_id.remove();
        }
        imp.viewed_message_ids.borrow_mut().clear();
        imp.reported_viewed_message_ids.borrow_mut().clear();
        imp.viewed_message_ids_changed.set(false);
        imp.history_generation
            .set(imp.history_generation.get().wrapping_add(1));
        imp.is_loading_messages.set(false);
        imp.prepend_anchor_upper.set(None);
        imp.active_topic_id.set(None);

        if let Some(bar) = imp.search_bar.get() {
            bar.set_topic_id(None);
            bar.set_chat(chat);
        }
        if let Some(bar) = imp.pinned_bar.get() {
            bar.set_topic_id(None);
            bar.set_chat(chat);
        }
        if let Some(bar) = imp.forum_topics_bar.get() {
            bar.set_chat(chat);
        }
        if let Some(bar) = imp.inline_results_bar.get() {
            bar.dismiss();
            bar.set_topic_id(None);
            bar.set_reply_to_message_id(None);
            bar.set_chat(chat);
        }

        if let Some(chat) = chat {
            self.action_set_enabled(
                "chat-history.leave-chat",
                match chat.chat_type() {
                    model::ChatType::BasicGroup(data) => {
                        data.status().0 != tdlib::enums::ChatMemberStatus::Left
                    }
                    model::ChatType::Supergroup(data) => {
                        data.status().0 != tdlib::enums::ChatMemberStatus::Left
                    }
                    _ => false,
                },
            );

            self.load_history_for_chat(chat, None);
        }

        imp.chat.set(chat);
        self.notify("chat");
        imp.chat_action_bar.set_topic_id(None);
    }

    pub(crate) fn sticky(&self) -> bool {
        self.imp().sticky.get()
    }

    fn set_sticky(&self, sticky: bool) {
        if sticky {
            self.imp().prepend_anchor_upper.set(None);
        }
        if self.sticky() == sticky {
            return;
        }

        self.imp().sticky.set(sticky);
        self.notify("sticky");
    }

    fn reparent_forum_topics_bar(&self, bar: &ui::ForumTopicsBar) {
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

    fn handle_scroll_down(&self) {
        let imp = self.imp();
        // If we are far from the newest message (e.g. after jumping back in history),
        // reload at the newest message; otherwise scroll straight to the bottom.
        let needs_reload = self
            .chat()
            .and_then(|chat| chat.last_message().map(|m| m.id()))
            .is_some_and(|newest_id| {
                imp.model
                    .borrow()
                    .as_ref()
                    .is_some_and(|model| model.find_position_by_message_id(newest_id).is_none())
            });
        if needs_reload {
            if let Some(chat) = self.chat() {
                self.load_history_for_chat(&chat, imp.active_topic_id.get());
                return;
            }
        }
        self.set_sticky(true);
        self.scroll_down();
    }

    fn scroll_to_mention(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let active_topic_id = self.imp().active_topic_id.get();
        let gen = self.imp().history_generation.get();
        let message_topic = ui::message_topic_from_id(active_topic_id);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                match chat.oldest_unread_mention(message_topic).await {
                    Ok(Some(message_id)) => {
                        if obj.imp().history_generation.get() == gen
                            && obj.chat().as_ref() == Some(&chat)
                            && obj.imp().active_topic_id.get() == active_topic_id
                        {
                            obj.jump_to_message(message_id);
                        }
                    }
                    Ok(None) => log::debug!("No unread mention in chat {}", chat.id()),
                    Err(e) => log::warn!("Failed to find unread mentions: {e:?}"),
                }
            }
        ));
    }

    fn scroll_down(&self) {
        let imp = self.imp();

        imp.is_auto_scrolling.set(true);

        if let Some(model) = imp.list_view.model() {
            let n = model.n_items();
            if n > 0 {
                imp.list_view
                    .scroll_to(n - 1, gtk::ListScrollFlags::NONE, None);
            }
        }

        if let Some(adj) = imp.list_view.vadjustment() {
            let target = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value(target);
            if adj.value() + adj.page_size() >= adj.upper() - 1.0 {
                imp.is_auto_scrolling.set(false);
                self.set_sticky(true);
            }
        }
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
                if let Err(e) = tdlib::functions::view_messages(
                    chat_id,
                    viewed_message_ids,
                    None,
                    true,
                    client_id,
                )
                .await
                {
                    log::warn!("Failed to mark messages as viewed: {e:?}");
                }
            });
        }
    }
}

fn extract_selectable_message_id(item: Option<&glib::Object>) -> Option<i64> {
    let item = item?.downcast_ref::<model::ChatHistoryItem>()?;
    match item.type_() {
        model::ChatHistoryItemType::Message(message) => Some(message.id()),
        model::ChatHistoryItemType::Album(messages) => messages.first().map(|m| m.id()),
        model::ChatHistoryItemType::DayDivider(_) => None,
    }
}

fn list_item_history_row(list_item: &gtk::ListItem) -> Option<ui::ChatHistoryRow> {
    let container = list_item.child()?.downcast::<gtk::Box>().ok()?;
    container.last_child()?.downcast::<ui::ChatHistoryRow>().ok()
}

mod reversed_list_model {
    use std::cell::RefCell;

    use gio::subclass::prelude::*;
    use glib::clone;
    use gtk::gio;
    use gtk::glib;
    use gtk::prelude::*;

    mod imp {
        use super::*;

        #[derive(Debug, Default)]
        pub(crate) struct ReversedListModel {
            pub(super) model: RefCell<Option<gio::ListModel>>,
            pub(super) signal_id: RefCell<Option<glib::SignalHandlerId>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for ReversedListModel {
            const NAME: &'static str = "PaplReversedListModel";
            type Type = super::ReversedListModel;
            type Interfaces = (gio::ListModel,);
        }

        impl ObjectImpl for ReversedListModel {
            fn dispose(&self) {
                if let (Some(model), Some(handler_id)) = (
                    self.model.borrow_mut().take(),
                    self.signal_id.borrow_mut().take(),
                ) {
                    model.disconnect(handler_id);
                }
            }
        }

        impl ListModelImpl for ReversedListModel {
            fn item_type(&self) -> glib::Type {
                self.model
                    .borrow()
                    .as_ref()
                    .map(|m| m.item_type())
                    .unwrap_or_else(glib::Object::static_type)
            }

            fn n_items(&self) -> u32 {
                self.model.borrow().as_ref().map_or(0, |m| m.n_items())
            }

            fn item(&self, position: u32) -> Option<glib::Object> {
                let model = self.model.borrow();
                let model = model.as_ref()?;
                let n = model.n_items();
                if position >= n {
                    return None;
                }
                model.item(n - 1 - position)
            }
        }
    }

    glib::wrapper! {
        pub(crate) struct ReversedListModel(ObjectSubclass<imp::ReversedListModel>)
            @implements gio::ListModel;
    }

    impl ReversedListModel {
        pub(crate) fn new(model: &impl IsA<gio::ListModel>) -> Self {
            let obj: Self = glib::Object::new();
            let model: gio::ListModel = model.clone().upcast();

            let handler_id = model.connect_items_changed(clone!(
                #[weak]
                obj,
                move |inner, position, removed, added| {
                    let new_len = inner.n_items();
                    let rev_pos = new_len.saturating_sub(position + added);
                    obj.items_changed(rev_pos, removed, added);
                }
            ));

            let imp = obj.imp();
            imp.model.replace(Some(model));
            imp.signal_id.replace(Some(handler_id));

            obj
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::RefCell;
        use std::rc::Rc;

        #[test]
        fn reversed_list_model_reverses_items_and_changes() {
            let store = gio::ListStore::new::<gio::SimpleAction>();
            store.append(&gio::SimpleAction::new("newest", None));
            store.append(&gio::SimpleAction::new("middle", None));
            store.append(&gio::SimpleAction::new("oldest", None));

            let reversed = ReversedListModel::new(&store);
            assert_eq!(reversed.n_items(), 3);
            assert_eq!(
                reversed
                    .item(0)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "oldest"
            );
            assert_eq!(
                reversed
                    .item(2)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "newest"
            );
            assert!(reversed.item(3).is_none());

            let events = Rc::new(RefCell::new(Vec::new()));
            let events_clone = events.clone();
            reversed.connect_items_changed(move |_, pos, rem, add| {
                events_clone.borrow_mut().push((pos, rem, add));
            });

            // Appending older items at the end of `store` prepends them at position 0 of `reversed`
            store.append(&gio::SimpleAction::new("even_older", None));
            assert_eq!(*events.borrow(), vec![(0, 0, 1)]);
            assert_eq!(
                reversed
                    .item(0)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "even_older"
            );

            // Inserting a brand-new message at position 0 of `store` appends at the end of `reversed`
            store.insert(0, &gio::SimpleAction::new("brand_new", None));
            assert_eq!(*events.borrow(), vec![(0, 0, 1), (4, 0, 1)]);
            assert_eq!(
                reversed
                    .item(4)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "brand_new"
            );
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

        // Enter selection mode with an initial message ID
        state.enter(42);
        assert!(state.is_active());
        assert_eq!(state.count(), 1);
        assert!(state.is_selected(42));
        assert!(!state.is_selected(10));

        // Toggle on additional messages in unsorted order
        assert!(state.toggle(100));
        assert!(state.toggle(15));
        assert_eq!(state.count(), 3);
        assert_eq!(state.sorted_ids(), vec![15, 42, 100]);

        // Toggle off a message while others remain selected
        assert!(!state.toggle(42));
        assert!(state.is_active());
        assert!(!state.is_selected(42));
        assert_eq!(state.sorted_ids(), vec![15, 100]);

        // Toggle off remaining items — unchecking the last one auto-exits selection mode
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
        // Empty selection -> Unavailable
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[]),
            BulkDeleteMode::Unavailable
        );
        // Saved Messages -> AlwaysRevoke (no checkbox)
        assert_eq!(
            compute_bulk_delete_mode(true, false, &[(true, true, false)]),
            BulkDeleteMode::AlwaysRevoke
        );
        // Supergroup/channel with full permissions -> AlwaysRevoke
        assert_eq!(
            compute_bulk_delete_mode(false, true, &[(true, false, true), (true, false, true)]),
            BulkDeleteMode::AlwaysRevoke
        );
        // Supergroup/channel where one message cannot be deleted -> Unavailable
        assert_eq!(
            compute_bulk_delete_mode(false, true, &[(true, false, true), (true, false, false)]),
            BulkDeleteMode::Unavailable
        );
        // Private chat where all messages can be deleted both ways -> OptionalRevoke
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, true, true), (true, true, true)]),
            BulkDeleteMode::OptionalRevoke
        );
        // Private chat where one message can only be deleted for self -> SelfOnly
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, true, true), (true, true, false)]),
            BulkDeleteMode::SelfOnly
        );
        // Private chat where none can be deleted -> Unavailable
        assert_eq!(
            compute_bulk_delete_mode(false, false, &[(true, false, false)]),
            BulkDeleteMode::Unavailable
        );
    }
}
