use adw::subclass::prelude::*;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;

use super::reversed_list_model::ReversedListModel;
use crate::model;
use crate::ui;
use crate::utils;

pub(crate) const BOTTOM_SNAP_THRESHOLD: f64 = 48.0;
const SCROLL_UP_EPSILON: f64 = 0.5;
const TOP_EDGE_ANCHOR_THRESHOLD: f64 = 2.0;
const RECENT_SEND_WINDOW_US: i64 = 3_000_000;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScrollGeometry {
    pub value: f64,
    pub page_size: f64,
    pub upper: f64,
}

impl ScrollGeometry {
    pub(crate) fn is_at_bottom(self) -> bool {
        self.value + self.page_size >= self.upper - BOTTOM_SNAP_THRESHOLD
    }

    pub(crate) fn should_load_older(self) -> bool {
        self.value < self.page_size * 3.0 || self.upper <= self.page_size * 3.0
    }

    pub(crate) fn is_pinned_at_top_edge(self) -> bool {
        self.value <= TOP_EDGE_ANCHOR_THRESHOLD
    }
}

/// Computes `(next_sticky, next_is_auto_scrolling)` from a `vadjustment` `value-changed` event.
///
/// Growing `upper` when a new message arrives at the bottom does not lower `value`,
/// so `sticky` is only cleared when the user genuinely scrolls upward away from the bottom.
pub(crate) fn next_sticky_on_value_changed(
    current_sticky: bool,
    is_auto_scrolling: bool,
    prev_value: f64,
    geom: ScrollGeometry,
) -> (bool, bool) {
    let at_bottom = geom.is_at_bottom();
    if is_auto_scrolling {
        if at_bottom {
            (true, false)
        } else {
            (current_sticky, true)
        }
    } else if at_bottom {
        (true, false)
    } else if geom.value < prev_value - SCROLL_UP_EPSILON {
        (false, false)
    } else {
        (current_sticky, false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReversedListChangeAction {
    None,
    AnchorTopPrepended(u32),
    AutoScrollBottom { force_sticky: bool },
}

#[cfg(test)]
pub(crate) fn classify_reversed_items_changed(
    rev_pos: u32,
    removed: u32,
    added: u32,
    new_len: u32,
    sticky: bool,
    pinned_at_top_edge: bool,
    outgoing_just_sent: bool,
) -> ReversedListChangeAction {
    classify_reversed_items_changed_with_tail(
        rev_pos,
        removed,
        added,
        new_len,
        0,
        sticky,
        pinned_at_top_edge,
        outgoing_just_sent,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_reversed_items_changed_with_tail(
    rev_pos: u32,
    removed: u32,
    added: u32,
    new_len: u32,
    trailing_sponsored_count: u32,
    sticky: bool,
    pinned_at_top_edge: bool,
    outgoing_just_sent: bool,
) -> ReversedListChangeAction {
    if added == 0 || new_len == 0 {
        return ReversedListChangeAction::None;
    }

    let bottom_edge = new_len.saturating_sub(trailing_sponsored_count);
    if rev_pos + added >= bottom_edge && (sticky || outgoing_just_sent) {
        return ReversedListChangeAction::AutoScrollBottom {
            force_sticky: outgoing_just_sent,
        };
    }

    if rev_pos == 0 && removed == 0 && !sticky && new_len > added && pinned_at_top_edge {
        return ReversedListChangeAction::AnchorTopPrepended(added);
    }

    ReversedListChangeAction::None
}

fn is_outgoing_just_sent(item: Option<&glib::Object>, within_recent_send: bool) -> bool {
    let Some(item) = item.and_then(|o| o.downcast_ref::<model::ChatHistoryItem>()) else {
        return false;
    };
    match item.type_() {
        model::ChatHistoryItemType::Message(msg) => {
            msg.is_outgoing() && (msg.sending_state().is_some() || within_recent_send)
        }
        model::ChatHistoryItemType::Album(msgs) => msgs
            .last()
            .is_some_and(|msg| msg.is_outgoing() && (msg.sending_state().is_some() || within_recent_send)),
        model::ChatHistoryItemType::DayDivider(_) => false,
    }
}

impl super::ChatHistory {
    pub(super) fn setup_scroll_handlers(&self) {
        let Some(adj) = self.imp().list_view.vadjustment() else {
            return;
        };

        adj.connect_value_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |adj| {
                obj.schedule_view_messages();

                let imp = obj.imp();
                let val = adj.value();
                let prev_val = imp.last_scroll_value.replace(val);

                if imp.is_loading_messages.get() {
                    return;
                }

                // While actively settling a send / scroll-down across GTK layout frames,
                // do not let intermediate GtkListView anchor shifts flip sticky = false.
                if imp.bottom_settle_frames.get() > 0 {
                    return;
                }

                let geom = ScrollGeometry {
                    value: val,
                    page_size: adj.page_size(),
                    upper: adj.upper(),
                };
                let (next_sticky, next_auto_scrolling) = next_sticky_on_value_changed(
                    obj.sticky(),
                    imp.is_auto_scrolling.get(),
                    prev_val,
                    geom,
                );
                imp.is_auto_scrolling.set(next_auto_scrolling);
                obj.set_sticky(next_sticky);

                if next_auto_scrolling || !imp.has_more_older.get() || !geom.should_load_older() {
                    return;
                }

                if let Some(model) = imp.model.borrow().as_ref().cloned() {
                    let gen = imp.history_generation.get();
                    imp.is_loading_messages.set(true);

                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        #[weak]
                        model,
                        async move {
                            let result = model.load_older_messages(40).await;
                            let imp = obj.imp();
                            if imp.history_generation.get() != gen {
                                return;
                            }
                            match result {
                                Ok(true) => {}
                                Ok(false) => imp.has_more_older.set(false),
                                Err(model::ChatHistoryError::AlreadyLoading) => {}
                                Err(model::ChatHistoryError::Tdlib(e)) => {
                                    log::warn!("Couldn't load more chat messages: {:?}", e);
                                }
                            }
                            imp.is_loading_messages.set(false);
                        }
                    ));
                }
            }
        ));

        adj.connect_upper_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |adj| {
                let imp = obj.imp();
                let new_upper = adj.upper();
                imp.last_upper.set(new_upper);

                if obj.sticky()
                    || imp.is_auto_scrolling.get()
                    || imp.bottom_settle_frames.get() > 0
                {
                    let target = (new_upper - adj.page_size()).max(0.0);
                    adj.set_value(target);
                    imp.last_scroll_value.set(adj.value());
                }
            }
        ));

        // When ChatActionBar shrinks (reply bar dismissed, multiline collapsed, recording finished)
        // or the window resizes, `page_size` grows while `upper` stays unchanged; keep bottom pinned!
        adj.connect_page_size_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |adj| {
                let imp = obj.imp();
                if obj.sticky()
                    || imp.is_auto_scrolling.get()
                    || imp.bottom_settle_frames.get() > 0
                {
                    let target = (adj.upper() - adj.page_size()).max(0.0);
                    adj.set_value(target);
                    imp.last_scroll_value.set(adj.value());
                }
            }
        ));
    }

    pub(super) fn connect_reversed_model_scroll(
        &self,
        reversed_model: &ReversedListModel,
        gen: u64,
    ) {
        reversed_model.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |reversed, rev_pos, removed, added| {
                let imp = obj.imp();
                if imp.history_generation.get() != gen {
                    return;
                }

                let new_len = reversed.n_items();
                let history_len = imp
                    .model
                    .borrow()
                    .as_ref()
                    .map(|m| m.n_items())
                    .unwrap_or(new_len);
                let trailing_sponsored = new_len.saturating_sub(history_len);
                let pinned_at_top = imp.list_view.vadjustment().is_some_and(|adj| {
                    ScrollGeometry {
                        value: adj.value(),
                        page_size: adj.page_size(),
                        upper: adj.upper(),
                    }
                    .is_pinned_at_top_edge()
                });
                let within_recent_send = imp.last_send_at_us.get() > 0
                    && glib::monotonic_time().saturating_sub(imp.last_send_at_us.get())
                        < RECENT_SEND_WINDOW_US;
                let bottom_edge = new_len.saturating_sub(trailing_sponsored);
                let outgoing_just_sent = added > 0
                    && rev_pos + added >= bottom_edge
                    && is_outgoing_just_sent(
                        reversed.item(rev_pos + added - 1).as_ref(),
                        within_recent_send,
                    );

                match classify_reversed_items_changed_with_tail(
                    rev_pos,
                    removed,
                    added,
                    new_len,
                    trailing_sponsored,
                    obj.sticky(),
                    pinned_at_top,
                    outgoing_just_sent,
                ) {
                    ReversedListChangeAction::AnchorTopPrepended(shift) => {
                        imp.list_view
                            .scroll_to(shift, gtk::ListScrollFlags::NONE, None);
                    }
                    ReversedListChangeAction::AutoScrollBottom { force_sticky } => {
                        if force_sticky {
                            obj.set_sticky(true);
                        }
                        obj.schedule_bottom_settle(if force_sticky { 8 } else { 5 });
                    }
                    ReversedListChangeAction::None => {}
                }
            }
        ));
    }

    pub(crate) fn sticky(&self) -> bool {
        self.imp().sticky.get()
    }

    pub(super) fn set_sticky(&self, sticky: bool) {
        if self.sticky() == sticky {
            return;
        }

        self.imp().sticky.set(sticky);
        self.notify("sticky");
    }

    pub(super) fn handle_scroll_down(&self) {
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

    pub(super) fn scroll_to_mention(&self) {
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

    pub(crate) fn scroll_to_bottom_on_send(&self) {
        let imp = self.imp();
        imp.last_send_at_us.set(glib::monotonic_time());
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
        self.schedule_bottom_settle(10);
    }

    pub(super) fn scroll_down(&self) {
        self.set_sticky(true);
        self.schedule_bottom_settle(6);
    }

    fn schedule_bottom_settle(&self, frames: u8) {
        let imp = self.imp();
        imp.is_auto_scrolling.set(true);
        imp.bottom_settle_frames
            .set(imp.bottom_settle_frames.get().max(frames));

        if let Some(model) = imp.list_view.model() {
            let n = model.n_items();
            if n > 0 {
                imp.list_view
                    .scroll_to(n - 1, gtk::ListScrollFlags::NONE, None);
            }
        }

        if imp.bottom_settle_tick.borrow().is_some() {
            return;
        }

        let gen = imp.history_generation.get();
        let tick_id = imp.list_view.add_tick_callback(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |list_view, _| {
                let imp = obj.imp();
                if imp.history_generation.get() != gen {
                    imp.bottom_settle_frames.set(0);
                    imp.is_auto_scrolling.set(false);
                    imp.bottom_settle_tick.replace(None);
                    return glib::ControlFlow::Break;
                }

                let remaining = imp.bottom_settle_frames.get();
                if let Some(model) = list_view.model() {
                    let n = model.n_items();
                    if n > 0 && remaining >= 4 {
                        list_view.scroll_to(n - 1, gtk::ListScrollFlags::NONE, None);
                    }
                }
                if let Some(adj) = list_view.vadjustment() {
                    let target = (adj.upper() - adj.page_size()).max(0.0);
                    adj.set_value(target);
                    imp.last_scroll_value.set(adj.value());
                }

                if remaining <= 1 {
                    imp.bottom_settle_frames.set(0);
                    imp.is_auto_scrolling.set(false);
                    imp.bottom_settle_tick.replace(None);
                    obj.set_sticky(true);
                    glib::ControlFlow::Break
                } else {
                    imp.bottom_settle_frames.set(remaining - 1);
                    glib::ControlFlow::Continue
                }
            }
        ));
        imp.bottom_settle_tick.replace(Some(tick_id));
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn sticky_stays_true_when_upper_grows_for_new_message() {
        // User sits at bottom (value=900, page=500, upper=1400).
        // New message arrives so upper grows to 1480 before scroll_down() runs.
        let (sticky, auto) = next_sticky_on_value_changed(
            true,
            false,
            900.0,
            ScrollGeometry {
                value: 900.0,
                page_size: 500.0,
                upper: 1480.0,
            },
        );
        assert!(sticky, "growing upper must not clear sticky");
        assert!(!auto);
    }

    #[test]
    fn sticky_clears_only_when_user_genuinely_scrolls_up() {
        let (sticky, auto) = next_sticky_on_value_changed(
            true,
            false,
            900.0,
            ScrollGeometry {
                value: 820.0,
                page_size: 500.0,
                upper: 1400.0,
            },
        );
        assert!(!sticky);
        assert!(!auto);

        // Subpixel jitter < 0.5 px does not clear sticky
        let (sticky_jitter, _) = next_sticky_on_value_changed(
            true,
            false,
            900.0,
            ScrollGeometry {
                value: 899.7,
                page_size: 500.0,
                upper: 1480.0,
            },
        );
        assert!(sticky_jitter);
    }

    #[test]
    fn sticky_re_engages_within_bottom_snap_threshold() {
        // Fractional scaling / subpixel padding leaves value 20px above upper - page_size
        let (sticky, auto) = next_sticky_on_value_changed(
            false,
            false,
            800.0,
            ScrollGeometry {
                value: 880.0,
                page_size: 500.0,
                upper: 1400.0,
            },
        );
        assert!(sticky);
        assert!(!auto);
    }

    #[test]
    fn reversed_items_changed_routes_top_prepend_and_bottom_insert_cleanly() {
        // Prepending 40 older messages while user is mid-list (adj.value > 2.0):
        // GtkListView anchors the item itself -> None (no double-shift!).
        assert_eq!(
            classify_reversed_items_changed(0, 0, 40, 80, false, false, false),
            ReversedListChangeAction::None
        );

        // Prepending 40 older messages while user is pinned at top edge (adj.value <= 2.0):
        // Anchor once to index 40.
        assert_eq!(
            classify_reversed_items_changed(0, 0, 40, 80, false, true, false),
            ReversedListChangeAction::AnchorTopPrepended(40)
        );

        // New incoming message at bottom while sticky -> auto-scroll bottom.
        assert_eq!(
            classify_reversed_items_changed(80, 0, 1, 81, true, false, false),
            ReversedListChangeAction::AutoScrollBottom {
                force_sticky: false
            }
        );

        // Outgoing message just sent by user while scrolled up -> force sticky & scroll bottom.
        assert_eq!(
            classify_reversed_items_changed(80, 0, 1, 81, false, false, true),
            ReversedListChangeAction::AutoScrollBottom { force_sticky: true }
        );
    }
}
