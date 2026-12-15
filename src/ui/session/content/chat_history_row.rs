use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use std::cell::Cell;
use std::time::{Duration, Instant};
use gtk::glib;

use crate::model;
use crate::strings;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryRow {
        /// Weak handle to owning `ChatHistory` so map/unmap never walk `.ancestor(...)` on scroll.
        pub(super) chat_history: glib::WeakRef<ui::ChatHistory>,
        /// A `ChatHistoryItem` or `SponsoredMessage`
        pub(super) item: RefCell<Option<glib::Object>>,
        /// Persistent container holding both cached child rows with visibility toggling
        /// so DayDivider recycling never unparents/restyles the `MessageRow` subtree.
        pub(super) stack_box: RefCell<Option<gtk::Box>>,
        pub(super) message_row: RefCell<Option<ui::MessageRow>>,
        pub(super) event_row: RefCell<Option<ui::EventRow>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryRow {
        const NAME: &'static str = "PaplChatHistoryRow";
        type Type = super::ChatHistoryRow;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ChatHistoryRow {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<glib::Object>("item")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().unbind();
            self.obj().set_child(gtk::Widget::NONE);
            self.stack_box.replace(None);
            self.message_row.replace(None);
            self.event_row.replace(None);
            self.chat_history.set(None);
        }
    }

    impl WidgetImpl for ChatHistoryRow {
        fn map(&self) {
            self.parent_map();
            self.perform_history_action(ui::ChatHistory::add_to_viewed_message_ids);
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.perform_history_action(ui::ChatHistory::remove_from_viewed_message_ids);
        }
    }
    impl BinImpl for ChatHistoryRow {}

    impl ChatHistoryRow {
        fn perform_history_action<F: Fn(&ui::ChatHistory, i64)>(&self, op: F) {
            let Some(chat_history) = self.chat_history.upgrade().or_else(|| {
                let found = self
                    .obj()
                    .ancestor(ui::ChatHistory::static_type())
                    .and_downcast::<ui::ChatHistory>();
                if let Some(ref ch) = found {
                    self.chat_history.set(Some(ch));
                }
                found
            }) else {
                return;
            };

            if let Some(item) = &*self.item.borrow() {
                if let Some(item) = item.downcast_ref::<model::ChatHistoryItem>() {
                    match item.type_() {
                        model::ChatHistoryItemType::Message(message) => {
                            op(&chat_history, message.id());
                        }
                        model::ChatHistoryItemType::Album(messages) => {
                            for message in messages {
                                op(&chat_history, message.id());
                            }
                        }
                        model::ChatHistoryItemType::DayDivider(_) => {}
                    }
                } else if let Some(message) = item.downcast_ref::<model::SponsoredMessage>() {
                    op(&chat_history, message.message_id());
                }
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryRow(ObjectSubclass<imp::ChatHistoryRow>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatHistoryRow {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatHistoryRow {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn new_for_history(history: &ui::ChatHistory) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().chat_history.set(Some(history));
        obj
    }

    fn ensure_container(&self) -> gtk::Box {
        let imp = self.imp();
        if let Some(container) = imp.stack_box.borrow().as_ref() {
            return container.clone();
        }
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        self.set_child(Some(&container));
        imp.stack_box.replace(Some(container.clone()));
        container
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().to_owned()
    }

    /// Called by `SignalListItemFactory::unbind` when a row leaves the viewport/pool.
    pub(crate) fn unbind(&self) {
        if let Some(row) = self.imp().message_row.borrow().as_ref() {
            row.unbind();
        }
        self.imp().item.replace(None);
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        if self.item() == item {
            return;
        }

        if let Some(ref item) = item {
            if let Some(item) = item.downcast_ref::<model::ChatHistoryItem>() {
                match item.type_() {
                    model::ChatHistoryItemType::Message(message) => {
                        use tdlib::enums::MessageContent::*;

                        let is_event = message.with_content(|content| {
                            matches!(
                                content,
                                MessageExpiredPhoto
                                    | MessageExpiredVideo
                                    | MessageCall(_)
                                    | MessageBasicGroupChatCreate(_)
                                    | MessageSupergroupChatCreate(_)
                                    | MessageChatChangeTitle(_)
                                    | MessageChatChangePhoto(_) // TODO: Show photo thumbnail
                                    | MessageChatDeletePhoto
                                    | MessageChatAddMembers(_)
                                    | MessageChatJoinByLink
                                    | MessageChatJoinByRequest
                                    | MessageChatDeleteMember(_)
                                    | MessagePinMessage(_)
                                    | MessageScreenshotTaken
                                    | MessageGameScore(_)
                                    | MessageContactRegistered
                                    | MessageVideoChatScheduled(_)
                                    | MessageVideoChatStarted(_)
                                    | MessageVideoChatEnded(_)
                                    | MessageInviteVideoChatParticipants(_)
                            )
                        });
                        if is_event {
                            self.get_or_create_event_row()
                                .set_label(&strings::message_content(message));
                        } else {
                            self.update_or_create_message_row(message.to_owned().upcast());
                        }
                    }
                    model::ChatHistoryItemType::Album(messages) => {
                        if messages.len() == 1 {
                            self.update_or_create_message_row(messages[0].to_owned().upcast());
                        } else if !messages.is_empty() {
                            self.update_or_create_message_row(item.to_owned().upcast());
                        }
                    }
                    model::ChatHistoryItemType::DayDivider(_) => {
                        let date = item
                            .formatted_day_divider(current_local_year())
                            .unwrap_or_default();

                        let child = self.get_or_create_event_row();
                        child.set_label(&date);
                    }
                }
            } else if let Some(sponsored_message) = item.downcast_ref::<model::SponsoredMessage>() {
                let content = &sponsored_message.content().0;
                if !matches!(content, tdlib::enums::MessageContent::MessageText(_)) {
                    log::warn!("Unexpected sponsored message of type: {:?}", content);
                }

                self.update_or_create_message_row(sponsored_message.to_owned().upcast());
            } else {
                unreachable!("Unexpected item type: {:?}", item);
            }
        }

        self.imp().item.replace(item);
        self.notify("item");
    }

    fn update_or_create_message_row(&self, message: glib::Object) {
        let imp = self.imp();
        if let Some(event) = imp.event_row.borrow().as_ref() {
            if event.is_visible() {
                event.set_visible(false);
            }
        }
        let container = self.ensure_container();
        let existing = imp.message_row.borrow().clone();
        if let Some(row) = existing {
            row.set_message(message);
            if !row.is_visible() {
                row.set_visible(true);
            }
        } else {
            // Parent BEFORE `set_message` so HiDPI `scale_factor()` is known on first bind.
            let row = ui::MessageRow::new_empty();
            container.append(&row);
            row.set_message(message);
            imp.message_row.replace(Some(row));
        }
    }

    fn get_or_create_event_row(&self) -> ui::EventRow {
        let imp = self.imp();
        if let Some(row) = imp.message_row.borrow().as_ref() {
            row.unbind();
            if row.is_visible() {
                row.set_visible(false);
            }
        }
        let container = self.ensure_container();
        let existing = imp.event_row.borrow().clone();
        if let Some(row) = existing {
            if !row.is_visible() {
                row.set_visible(true);
            }
            row
        } else {
            let row = ui::EventRow::new();
            container.append(&row);
            imp.event_row.replace(Some(row.clone()));
            row
        }
    }
}

fn current_local_year() -> i32 {
    thread_local! {
        static YEAR_CACHE: Cell<Option<(Instant, i32)>> = const { Cell::new(None) };
    }

    YEAR_CACHE.with(|cache| {
        if let Some((checked_at, year)) = cache.get() {
            if checked_at.elapsed() < Duration::from_secs(60) {
                return year;
            }
        }
        let year = glib::DateTime::now_local()
            .map(|d| d.year())
            .unwrap_or_default();
        cache.set(Some((Instant::now(), year)));
        year
    })
}
