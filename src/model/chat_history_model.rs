use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::OnceLock;

use gio::prelude::*;
use gio::subclass::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;
use thiserror::Error;

use crate::model;

#[derive(Error, Debug)]
pub(crate) enum ChatHistoryError {
    #[error("The chat history is already loading messages")]
    AlreadyLoading,
    #[error("TDLib error: {0:?}")]
    Tdlib(tdlib::types::Error),
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryModel {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: Cell<Option<i32>>,
        pub(super) is_loading: Cell<bool>,
        pub(super) list: RefCell<VecDeque<model::ChatHistoryItem>>,
        pub(super) new_message_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) deleted_message_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryModel {
        const NAME: &'static str = "ChatHistoryModel";
        type Type = super::ChatHistoryModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatHistoryModel {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .read_only()
                    .build()]
            })
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.try_chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            let chat = self.chat.upgrade();
            if let Some(handler_id) = self.new_message_handler.take() {
                if let Some(chat) = chat.as_ref() {
                    chat.disconnect(handler_id);
                }
            }
            if let Some(handler_id) = self.deleted_message_handler.take() {
                if let Some(chat) = chat.as_ref() {
                    chat.disconnect(handler_id);
                }
            }
        }
    }

    impl ListModelImpl for ChatHistoryModel {
        fn item_type(&self) -> glib::Type {
            model::ChatHistoryItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(glib::object::Cast::upcast_ref::<glib::Object>)
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryModel(ObjectSubclass<imp::ChatHistoryModel>)
        @implements gio::ListModel;
}

impl ChatHistoryModel {
    #[allow(dead_code)]
    pub(crate) fn new(chat: &model::Chat) -> Self {
        Self::new_with_topic(chat, None)
    }

    pub(crate) fn new_with_topic(chat: &model::Chat, topic_id: Option<i32>) -> Self {
        let obj: ChatHistoryModel = glib::Object::new();

        obj.imp().chat.set(Some(chat));
        obj.imp().topic_id.set(topic_id);

        let new_message_handler = chat.connect_new_message(clone!(
            #[weak]
            obj,
            move |_, message| {
                let active_topic = obj.imp().topic_id.get();
                if active_topic.is_some() && message.forum_topic_id() != active_topic {
                    return;
                }
                obj.push_front(message);
            }
        ));
        let deleted_message_handler = chat.connect_deleted_message(clone!(
            #[weak]
            obj,
            move |_, message| {
                obj.remove(message);
            }
        ));

        obj.imp()
            .new_message_handler
            .replace(Some(new_message_handler));
        obj.imp()
            .deleted_message_handler
            .replace(Some(deleted_message_handler));

        obj
    }

    pub(crate) fn find_position_by_message_id(&self, message_id: i64) -> Option<u32> {
        find_position_by_id(&self.imp().list.borrow(), message_id)
    }

    /// Loads older messages from this chat history.
    ///
    /// Returns `true` when more messages can be loaded.
    pub(crate) async fn load_older_messages(&self, limit: i32) -> Result<bool, ChatHistoryError> {
        let imp = self.imp();

        if imp.is_loading.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let Some(chat) = self.try_chat() else {
            return Ok(false);
        };

        let oldest_message_id = oldest_message_id_in(&imp.list.borrow()).unwrap_or_default();

        imp.is_loading.set(true);

        let result = match imp.topic_id.get() {
            Some(topic_id) => {
                chat.get_forum_topic_history(topic_id, oldest_message_id, limit)
                    .await
            }
            None => chat.get_chat_history(oldest_message_id, limit).await,
        };

        imp.is_loading.set(false);

        let messages = result.map_err(ChatHistoryError::Tdlib)?;

        if messages.is_empty() {
            return Ok(false);
        }

        self.append(messages);
        Ok(true)
    }

    /// Loads a history window centered around `target_message_id`, replacing the
    /// currently loaded list when jumping further back than nearby pages.
    ///
    /// Returns `Ok(true)` if `target_message_id` is present in the model afterwards.
    pub(crate) async fn load_around_message(
        &self,
        target_message_id: i64,
    ) -> Result<bool, ChatHistoryError> {
        if self.find_position_by_message_id(target_message_id).is_some() {
            return Ok(true);
        }

        let imp = self.imp();
        if imp.is_loading.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let Some(chat) = self.try_chat() else {
            return Ok(false);
        };
        let Some(session) = chat.session() else {
            return Ok(false);
        };
        let client_id = session.client_().id();
        let topic_id = imp.topic_id.get();

        imp.is_loading.set(true);

        // Prime TDLib's local database with the target message first when it is not cached yet;
        // otherwise `get_chat_history(from_message_id = target, offset = -25)` can return 0–1 rows
        // for old pinned messages that have not been loaded in this session.
        if chat.message(target_message_id).is_none() {
            let _ = chat.fetch_message(target_message_id).await;
        }

        let result = match topic_id {
            Some(tid) => {
                tdlib::functions::get_forum_topic_history(
                    chat.id(),
                    tid,
                    target_message_id,
                    -25,
                    50,
                    client_id,
                )
                .await
            }
            None => {
                tdlib::functions::get_chat_history(
                    chat.id(),
                    target_message_id,
                    -25,
                    50,
                    false,
                    client_id,
                )
                .await
            }
        };

        let mut messages: Vec<model::Message> = match result {
            Ok(tdlib::enums::Messages::Messages(data)) => data
                .messages
                .into_iter()
                .flatten()
                .map(|m| {
                    crate::services::file_verifier::verify_message_content(client_id, &m.content);
                    chat.upsert_td_message(m)
                })
                .collect(),
            Err(e) => {
                imp.is_loading.set(false);
                return Err(ChatHistoryError::Tdlib(e));
            }
        };

        if !messages.iter().any(|m| m.id() == target_message_id) || messages.len() <= 1 {
            let older_res = match topic_id {
                Some(tid) => {
                    tdlib::functions::get_forum_topic_history(
                        chat.id(),
                        tid,
                        target_message_id,
                        0,
                        40,
                        client_id,
                    )
                    .await
                }
                None => {
                    tdlib::functions::get_chat_history(
                        chat.id(),
                        target_message_id,
                        0,
                        40,
                        false,
                        client_id,
                    )
                    .await
                }
            };
            if let Ok(tdlib::enums::Messages::Messages(data)) = older_res {
                for m in data.messages.into_iter().flatten() {
                    if !messages.iter().any(|existing| existing.id() == m.id) {
                        crate::services::file_verifier::verify_message_content(
                            client_id,
                            &m.content,
                        );
                        messages.push(chat.upsert_td_message(m));
                    }
                }
            }
        }

        if !messages.iter().any(|m| m.id() == target_message_id) {
            if let Ok(msg) = chat.fetch_message(target_message_id).await {
                if topic_id.is_none() || msg.forum_topic_id() == topic_id {
                    messages.push(msg);
                }
            }
        }

        imp.is_loading.set(false);

        if messages.is_empty() {
            return Ok(false);
        }

        messages.sort_by_key(|m| std::cmp::Reverse(m.id()));
        messages.dedup_by_key(|m| m.id());

        self.replace_with(messages);
        Ok(self.find_position_by_message_id(target_message_id).is_some())
    }

    fn replace_with(&self, messages: Vec<model::Message>) {
        let old_len = {
            let mut list = self.imp().list.borrow_mut();
            let old_len = list.len() as u32;
            list.clear();
            old_len
        };
        if old_len > 0 {
            self.emit_change(Some((0, old_len, 0)));
        }
        self.append(messages);
    }

    fn emit_change(&self, change: Option<(u32, u32, u32)>) {
        if let Some((position, removed, added)) = change {
            self.upcast_ref::<gio::ListModel>()
                .items_changed(position, removed, added);
        }
    }

    fn push_front(&self, message: model::Message) {
        let change = {
            let mut list = self.imp().list.borrow_mut();
            push_front_item(&mut list, message)
        };
        self.emit_change(change);
    }

    fn append(&self, messages: Vec<model::Message>) {
        if messages.is_empty() {
            return;
        }

        let mut grouped = group_contiguous_albums::<model::ChatHistoryItem>(messages);

        // Emit the tail album stitch BEFORE growing `list`, so `n_items()` matches
        // `old_len - removed + added` during the first `items-changed` signal
        // (required by `ReversedListModel` and `GtkListItemManager`).
        let stitch_change = {
            let mut list = self.imp().list.borrow_mut();
            stitch_tail_album(&mut list, &mut grouped)
        };
        self.emit_change(stitch_change);

        let append_change = {
            let mut list = self.imp().list.borrow_mut();
            append_grouped_entries(&mut list, grouped)
        };
        self.emit_change(append_change);
    }

    fn remove(&self, message: model::Message) {
        let change = {
            let mut list = self.imp().list.borrow_mut();
            remove_message_by_id(&mut list, message.id())
        };
        self.emit_change(change);
    }

    pub(crate) fn try_chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }
}

/// Trait abstracting message metadata needed for album grouping and day dividers,
/// allowing both `model::Message` and lightweight test fixtures to share the exact
/// same history grouping logic.
trait HistoryMessage: Clone {
    fn id(&self) -> i64;
    fn date(&self) -> i32;
    fn media_album_id(&self) -> i64;
    fn is_album_media(&self) -> bool;
}

impl HistoryMessage for model::Message {
    fn id(&self) -> i64 {
        self.id()
    }

    fn date(&self) -> i32 {
        self.date()
    }

    fn media_album_id(&self) -> i64 {
        self.media_album_id()
    }

    fn is_album_media(&self) -> bool {
        self.is_album_media()
    }
}

/// Trait abstracting a `ChatHistoryItem` entry in the newest-first history list.
trait HistoryEntry: Clone {
    type Msg: HistoryMessage;

    fn from_message(msg: Self::Msg) -> Self;
    fn from_album(msgs: Vec<Self::Msg>) -> Self;
    fn from_day_divider(day: glib::DateTime) -> Self;

    fn as_message(&self) -> Option<&Self::Msg>;
    fn as_album(&self) -> Option<&[Self::Msg]>;
    fn as_day_divider(&self) -> Option<&glib::DateTime>;

    fn message_timestamp(&self) -> Option<glib::DateTime> {
        let date = if let Some(msg) = self.as_message() {
            msg.date()
        } else {
            let msgs = self.as_album()?;
            msgs.first()?.date()
        };
        glib::DateTime::from_unix_utc(date.into())
            .and_then(|t| t.to_local())
            .ok()
    }

    fn contains_message_id(&self, message_id: i64) -> bool {
        if let Some(msg) = self.as_message() {
            msg.id() == message_id
        } else if let Some(msgs) = self.as_album() {
            msgs.iter().any(|m| m.id() == message_id)
        } else {
            false
        }
    }

    fn oldest_message_id(&self) -> Option<i64> {
        if let Some(msg) = self.as_message() {
            Some(msg.id())
        } else if let Some(msgs) = self.as_album() {
            msgs.iter().map(|m| m.id()).min()
        } else {
            None
        }
    }

    fn album_group_id(&self) -> Option<i64> {
        if let Some(msg) = self.as_message() {
            msg.is_album_media().then(|| msg.media_album_id())
        } else if let Some(msgs) = self.as_album() {
            msgs.first()
                .filter(|m| m.is_album_media())
                .map(|m| m.media_album_id())
        } else {
            None
        }
    }

    fn cloned_messages(&self) -> Vec<Self::Msg> {
        if let Some(msg) = self.as_message() {
            vec![msg.clone()]
        } else if let Some(msgs) = self.as_album() {
            msgs.to_vec()
        } else {
            Vec::new()
        }
    }
}

impl HistoryEntry for model::ChatHistoryItem {
    type Msg = model::Message;

    fn from_message(msg: Self::Msg) -> Self {
        model::ChatHistoryItem::for_message(msg)
    }

    fn from_album(msgs: Vec<Self::Msg>) -> Self {
        model::ChatHistoryItem::for_album(msgs)
    }

    fn from_day_divider(day: glib::DateTime) -> Self {
        model::ChatHistoryItem::for_day_divider(day)
    }

    fn as_message(&self) -> Option<&Self::Msg> {
        if let model::ChatHistoryItemType::Message(msg) = self.type_() {
            Some(msg)
        } else {
            None
        }
    }

    fn as_album(&self) -> Option<&[Self::Msg]> {
        self.album_messages()
    }

    fn as_day_divider(&self) -> Option<&glib::DateTime> {
        if let model::ChatHistoryItemType::DayDivider(dt) = self.type_() {
            Some(dt)
        } else {
            None
        }
    }
}

fn entry_id_bounds<E: HistoryEntry>(entry: &E) -> Option<(i64, i64)> {
    if let Some(msg) = entry.as_message() {
        let id = msg.id();
        Some((id, id))
    } else if let Some(msgs) = entry.as_album() {
        let first = msgs.first()?.id();
        let last = msgs.last()?.id();
        Some((first.min(last), first.max(last)))
    } else {
        None
    }
}

fn find_position_by_id<E: HistoryEntry>(list: &VecDeque<E>, message_id: i64) -> Option<u32> {
    let mut lo = 0usize;
    let mut hi = list.len();

    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if let Some((min_id, max_id)) = entry_id_bounds(&list[mid]) {
            if message_id > max_id {
                hi = mid;
            } else if message_id < min_id {
                lo = mid + 1;
            } else if list[mid].contains_message_id(message_id) {
                return Some(mid as u32);
            } else {
                return None;
            }
        } else if let Some(probe) = (mid + 1..hi).find(|&i| entry_id_bounds(&list[i]).is_some()) {
            let (min_id, max_id) = entry_id_bounds(&list[probe]).unwrap();
            if message_id > max_id {
                hi = mid;
            } else if message_id < min_id {
                lo = probe + 1;
            } else if list[probe].contains_message_id(message_id) {
                return Some(probe as u32);
            } else {
                return None;
            }
        } else {
            let probe = (lo..mid)
            .rev()
            .find(|&i| entry_id_bounds(&list[i]).is_some())?;
            let (min_id, max_id) = entry_id_bounds(&list[probe]).unwrap();
            if message_id > max_id {
                hi = probe;
            } else if message_id < min_id {
                lo = mid + 1;
            } else if list[probe].contains_message_id(message_id) {
                return Some(probe as u32);
            } else {
                return None;
            }
        }
    }

    None
}

fn oldest_message_id_in<E: HistoryEntry>(list: &VecDeque<E>) -> Option<i64> {
    list.iter().rev().find_map(|item| item.oldest_message_id())
}

/// Merges `incoming` messages into `existing` messages of the same album, deduplicating
/// by message ID (keeping the newer entry on collision) and sorting ascending by ID
/// (chronological / top-left to bottom-right visual collage order).
fn merge_album_messages<M: HistoryMessage>(mut existing: Vec<M>, incoming: Vec<M>) -> Vec<M> {
    for msg in incoming {
        if let Some(slot) = existing.iter_mut().find(|m| m.id() == msg.id()) {
            *slot = msg;
        } else {
            existing.push(msg);
        }
    }
    existing.sort_by_key(|m| m.id());
    existing
}

fn entry_from_album_vec<E: HistoryEntry>(mut msgs: Vec<E::Msg>) -> Option<E> {
    msgs.sort_by_key(|m| m.id());
    match msgs.len() {
        0 => None,
        1 => Some(E::from_message(msgs.into_iter().next().unwrap())),
        _ => Some(E::from_album(msgs)),
    }
}

/// Groups contiguous photo/video messages sharing the same non-zero `media_album_id`
/// inside a newest-first batch into single `Album` entries (with messages sorted ascending by ID).
fn group_contiguous_albums<E: HistoryEntry>(messages: Vec<E::Msg>) -> Vec<E> {
    let mut grouped: Vec<E> = Vec::with_capacity(messages.len());
    let mut run_album_id: Option<i64> = None;
    let mut run_messages: Vec<E::Msg> = Vec::new();

    let flush_run = |run_messages: &mut Vec<E::Msg>, out: &mut Vec<E>| {
        if !run_messages.is_empty() {
            let taken = std::mem::take(run_messages);
            if let Some(entry) = entry_from_album_vec::<E>(taken) {
                out.push(entry);
            }
        }
    };

    for msg in messages {
        if msg.is_album_media() {
            let album_id = msg.media_album_id();
            if run_album_id == Some(album_id) {
                run_messages.push(msg);
            } else {
                flush_run(&mut run_messages, &mut grouped);
                run_album_id = Some(album_id);
                run_messages.push(msg);
            }
        } else {
            flush_run(&mut run_messages, &mut grouped);
            run_album_id = None;
            grouped.push(E::from_message(msg));
        }
    }
    flush_run(&mut run_messages, &mut grouped);

    grouped
}

/// Inserts/removes `DayDivider` items around a structural change at `(position, removed, added)`
/// and returns the adjusted `(position, removed, added)` notification for `gio::ListModel`.
fn reconcile_day_dividers<E: HistoryEntry>(
    list: &mut VecDeque<E>,
    position: u32,
    removed: u32,
    added: u32,
) -> (u32, u32, u32) {
    // 1. Insert day dividers where needed among newly added items.
    let added = {
        let position = position as usize;
        let added = added as usize;

        let mut previous_timestamp = if position + added < list.len() {
            list.get(position + added)
                .and_then(|item| item.message_timestamp())
        } else {
            None
        };
        let mut dividers: Vec<(usize, E)> = vec![];

        for (index, current) in list.range(position..position + added).enumerate().rev() {
            if let Some(current_timestamp) = current.message_timestamp() {
                if Some(current_timestamp.ymd()) != previous_timestamp.as_ref().map(|t| t.ymd()) {
                    let divider_pos = position + index + 1;
                    dividers.push((divider_pos, E::from_day_divider(current_timestamp.clone())));
                    previous_timestamp = Some(current_timestamp);
                }
            }
        }

        let dividers_len = dividers.len();
        for (div_pos, item) in dividers {
            list.insert(div_pos, item);
        }

        (added + dividers_len) as u32
    };

    // 2. Remove any day divider left orphaned after removing messages.
    let removed = {
        let mut removed = removed as usize;

        if removed > 0 {
            let position = position as usize;
            let item_at_pos = list.get(position);

            if item_at_pos.and_then(|i| i.as_day_divider()).is_some() {
                let item_before = if position > 0 {
                    list.get(position - 1)
                } else {
                    None
                };

                let before_is_divider_or_none =
                    item_before.is_none() || item_before.and_then(|i| i.as_day_divider()).is_some();

                if before_is_divider_or_none {
                    list.remove(position);
                    removed += 1;
                }
            }
        }

        removed as u32
    };

    // 3. Remove any now-duplicate day divider immediately preceding newly appended messages.
    let (position, removed) = {
        let mut removed = removed;
        let mut position = position as usize;

        if added > 0 && position > 0 {
            if let Some(last_added_timestamp) =
                list.get(position).and_then(|item| item.message_timestamp())
            {
                if let Some(date) = list.get(position - 1).and_then(|item| item.as_day_divider()) {
                    if date.ymd() == last_added_timestamp.ymd() {
                        list.remove(position - 1);
                        removed += 1;
                        position -= 1;
                    }
                }
            }
        }

        (position as u32, removed)
    };

    (position, removed, added)
}

fn push_front_item<E: HistoryEntry>(
    list: &mut VecDeque<E>,
    message: E::Msg,
) -> Option<(u32, u32, u32)> {
    if message.is_album_media() {
        let target_album_id = message.media_album_id();
        if let Some(front) = list.front() {
            if front.album_group_id() == Some(target_album_id) {
                let merged = merge_album_messages(front.cloned_messages(), vec![message]);
                if let Some(updated) = entry_from_album_vec(merged) {
                    list[0] = updated;
                    return Some((0, 1, 1));
                }
                return None;
            }
        }
    }

    list.push_front(E::from_message(message));
    Some(reconcile_day_dividers(list, 0, 0, 1))
}

/// If the newest newly-appended item shares a non-zero `media_album_id` with the oldest
/// non-divider item currently in `list`, stitches the pagination-split album in place and
/// returns the atomic `(position, 1, 1)` change without altering `list.len()`.
fn stitch_tail_album<E: HistoryEntry>(
    list: &mut VecDeque<E>,
    grouped: &mut Vec<E>,
) -> Option<(u32, u32, u32)> {
    let first_album_id = grouped.first().and_then(|item| item.album_group_id())?;
    let tail_idx = list
        .iter()
        .rposition(|item| item.as_day_divider().is_none())?;
    if list[tail_idx].album_group_id() != Some(first_album_id) {
        return None;
    }

    let incoming_entry = grouped.remove(0);
    let merged = merge_album_messages(
        list[tail_idx].cloned_messages(),
        incoming_entry.cloned_messages(),
    );
    let updated = entry_from_album_vec(merged)?;
    list[tail_idx] = updated;
    Some((tail_idx as u32, 1, 1))
}

/// Appends remaining grouped entries to the back of `list` and reconciles day dividers,
/// returning a single atomic `(position, removed, added)` notification matching `list.len()`.
fn append_grouped_entries<E: HistoryEntry>(
    list: &mut VecDeque<E>,
    grouped: Vec<E>,
) -> Option<(u32, u32, u32)> {
    if grouped.is_empty() {
        return None;
    }

    let start_index = list.len() as u32;
    let added = grouped.len() as u32;
    list.reserve(grouped.len());
    for entry in grouped {
        list.push_back(entry);
    }
    Some(reconcile_day_dividers(list, start_index, 0, added))
}

fn remove_message_by_id<E: HistoryEntry>(
    list: &mut VecDeque<E>,
    message_id: i64,
) -> Option<(u32, u32, u32)> {
    let index = find_position_by_id(list, message_id).map(|i| i as usize)?;

    if let Some(album_msgs) = list[index].as_album() {
        let remaining: Vec<E::Msg> = album_msgs
            .iter()
            .filter(|m| m.id() != message_id)
            .cloned()
            .collect();

        if let Some(replacement) = entry_from_album_vec(remaining) {
            list[index] = replacement;
            return Some((index as u32, 1, 1));
        }
    }

    list.remove(index);
    Some(reconcile_day_dividers(list, index as u32, 1, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct TestMsg {
        id: i64,
        date: i32,
        media_album_id: i64,
        is_media: bool,
    }

    impl TestMsg {
        fn text(id: i64, date: i32) -> Self {
            Self {
                id,
                date,
                media_album_id: 0,
                is_media: false,
            }
        }

        fn album_photo(id: i64, date: i32, album_id: i64) -> Self {
            Self {
                id,
                date,
                media_album_id: album_id,
                is_media: true,
            }
        }

        fn album_doc(id: i64, date: i32, album_id: i64) -> Self {
            Self {
                id,
                date,
                media_album_id: album_id,
                is_media: false,
            }
        }
    }

    impl HistoryMessage for TestMsg {
        fn id(&self) -> i64 {
            self.id
        }

        fn date(&self) -> i32 {
            self.date
        }

        fn media_album_id(&self) -> i64 {
            self.media_album_id
        }

        fn is_album_media(&self) -> bool {
            self.is_media && self.media_album_id != 0
        }
    }

    #[derive(Clone, Debug)]
    enum TestEntry {
        Message(TestMsg),
        Album(Vec<TestMsg>),
        DayDivider(glib::DateTime),
    }

    impl HistoryEntry for TestEntry {
        type Msg = TestMsg;

        fn from_message(msg: Self::Msg) -> Self {
            Self::Message(msg)
        }

        fn from_album(msgs: Vec<Self::Msg>) -> Self {
            Self::Album(msgs)
        }

        fn from_day_divider(day: glib::DateTime) -> Self {
            Self::DayDivider(day)
        }

        fn as_message(&self) -> Option<&Self::Msg> {
            match self {
                Self::Message(m) => Some(m),
                _ => None,
            }
        }

        fn as_album(&self) -> Option<&[Self::Msg]> {
            match self {
                Self::Album(msgs) => Some(msgs),
                _ => None,
            }
        }

        fn as_day_divider(&self) -> Option<&glib::DateTime> {
            match self {
                Self::DayDivider(dt) => Some(dt),
                _ => None,
            }
        }
    }

    /// Verifies strict `GListModel` + `ReversedListModel` invariants at the exact moment
    /// an `items_changed(pos, removed, added)` signal is emitted.
    fn assert_atomic_change(old_len: usize, new_len: usize, change: Option<(u32, u32, u32)>) {
        match change {
            None => assert_eq!(old_len, new_len, "no signal emitted but len changed"),
            Some((pos, removed, added)) => {
                let pos = pos as usize;
                let removed = removed as usize;
                let added = added as usize;
                assert!(
                    pos + removed <= old_len,
                    "out-of-bounds removal: pos={pos}, removed={removed}, old_len={old_len}"
                );
                assert_eq!(
                    old_len - removed + added,
                    new_len,
                    "n_items mismatch at emission: old_len={old_len}, pos={pos}, removed={removed}, added={added}, new_len={new_len}"
                );
                assert!(
                    pos + added <= new_len,
                    "out-of-bounds addition: pos={pos}, added={added}, new_len={new_len}"
                );
                // ReversedListModel maps (pos, removed, added) -> rev_pos = new_len - (pos + added)
                let rev_pos = new_len - (pos + added);
                assert!(
                    rev_pos + removed <= old_len,
                    "ReversedListModel out-of-bounds removal: rev_pos={rev_pos}, removed={removed}, old_len={old_len}"
                );
            }
        }
    }

    /// Mirrors `ChatHistoryModel::append`, checking GListModel invariants after EACH atomic step.
    fn append_checked(list: &mut VecDeque<TestEntry>, messages: Vec<TestMsg>) {
        if messages.is_empty() {
            return;
        }
        let mut grouped = group_contiguous_albums::<TestEntry>(messages);

        let old_len = list.len();
        let stitch = stitch_tail_album(list, &mut grouped);
        assert_atomic_change(old_len, list.len(), stitch);

        let old_len = list.len();
        let appended = append_grouped_entries(list, grouped);
        assert_atomic_change(old_len, list.len(), appended);
    }

    const DAY1: i32 = 1_700_000_000; // 2023-11-14
    const DAY2: i32 = DAY1 + 86_400; // 2023-11-15

    #[test]
    fn append_groups_contiguous_album_photos_and_keeps_non_media_separate() {
        let mut list: VecDeque<TestEntry> = VecDeque::new();

        // TDLib returns history newest-first
        let batch = vec![
            TestMsg::text(106, DAY1 + 60),
            TestMsg::album_photo(105, DAY1 + 50, 9001),
            TestMsg::album_photo(104, DAY1 + 49, 9001),
            TestMsg::album_photo(103, DAY1 + 48, 9001),
            // Audio/document messages with a media_album_id are NOT grouped into visual photo/video collages
            TestMsg::album_doc(102, DAY1 + 30, 9002),
            TestMsg::album_doc(101, DAY1 + 29, 9002),
        ];

        append_checked(&mut list, batch);

        // Expected: [Message(106), Album([103, 104, 105]), Message(102), Message(101), DayDivider(DAY1)]
        assert_eq!(list.len(), 5);
        assert_eq!(list[0].as_message().unwrap().id, 106);
        let album_ids: Vec<i64> = list[1].as_album().unwrap().iter().map(|m| m.id).collect();
        assert_eq!(album_ids, vec![103, 104, 105]);
        assert_eq!(list[2].as_message().unwrap().id, 102);
        assert_eq!(list[3].as_message().unwrap().id, 101);
        assert!(list[4].as_day_divider().is_some());

        // find_position_by_message_id matches every message ID inside the album
        assert_eq!(find_position_by_id(&list, 106), Some(0));
        assert_eq!(find_position_by_id(&list, 103), Some(1));
        assert_eq!(find_position_by_id(&list, 104), Some(1));
        assert_eq!(find_position_by_id(&list, 105), Some(1));
        assert_eq!(find_position_by_id(&list, 102), Some(2));
        assert_eq!(find_position_by_id(&list, 999), None);
    }

    #[test]
    fn push_front_merges_incoming_album_messages_in_place() {
        let mut list: VecDeque<TestEntry> = VecDeque::new();

        // First photo of album arrives live -> regular Message + DayDivider
        let old = list.len();
        let c1 = push_front_item(&mut list, TestMsg::album_photo(201, DAY2, 555));
        assert_atomic_change(old, list.len(), c1);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].as_message().unwrap().id, 201);

        // Second photo of same album arrives -> promotes Message(201) to Album([201, 202]) in-place
        let old = list.len();
        let c2 = push_front_item(&mut list, TestMsg::album_photo(202, DAY2 + 1, 555));
        assert_atomic_change(old, list.len(), c2);
        assert_eq!(c2, Some((0, 1, 1)));
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0].as_album().unwrap().iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![201, 202]
        );

        // Third photo of same album arrives -> expands Album([201, 202, 203])
        let old = list.len();
        let c3 = push_front_item(&mut list, TestMsg::album_photo(203, DAY2 + 2, 555));
        assert_atomic_change(old, list.len(), c3);
        assert_eq!(c3, Some((0, 1, 1)));
        assert_eq!(
            list[0].as_album().unwrap().iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![201, 202, 203]
        );

        // A text message breaks the album run
        let old = list.len();
        let c4 = push_front_item(&mut list, TestMsg::text(204, DAY2 + 5));
        assert_atomic_change(old, list.len(), c4);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].as_message().unwrap().id, 204);
        assert!(list[1].as_album().is_some());
    }

    #[test]
    fn append_stitches_album_split_across_pagination_boundary() {
        let mut list: VecDeque<TestEntry> = VecDeque::new();

        // Page 1 ends mid-album (only newest 2 photos of a 4-photo album)
        append_checked(
            &mut list,
            vec![
                TestMsg::text(310, DAY1 + 100),
                TestMsg::album_photo(304, DAY1 + 50, 777),
                TestMsg::album_photo(303, DAY1 + 49, 777),
            ],
        );
        assert_eq!(oldest_message_id_in(&list), Some(303));

        // Page 2 starts with the remaining 2 older photos of album 777 plus an older text message
        // and another older day's message (exercises both stitch + day-divider append steps).
        append_checked(
            &mut list,
            vec![
                TestMsg::album_photo(302, DAY1 + 48, 777),
                TestMsg::album_photo(301, DAY1 + 47, 777),
                TestMsg::text(300, DAY1 + 10),
                TestMsg::text(299, DAY1 - 86_400),
            ],
        );

        // Expected: [Message(310), Album([301, 302, 303, 304]), Message(300), DayDivider(DAY1), Message(299), DayDivider(DAY0)]
        assert_eq!(list.len(), 6);
        assert_eq!(
            list[1].as_album().unwrap().iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![301, 302, 303, 304]
        );
        assert_eq!(list[2].as_message().unwrap().id, 300);
        assert!(list[3].as_day_divider().is_some());
        assert_eq!(list[4].as_message().unwrap().id, 299);
        assert!(list[5].as_day_divider().is_some());
        assert_eq!(oldest_message_id_in(&list), Some(299));
    }

    #[test]
    fn remove_shrinks_album_unwraps_single_item_and_removes_last_item_with_divider() {
        let mut list: VecDeque<TestEntry> = VecDeque::new();

        append_checked(
            &mut list,
            vec![
                TestMsg::album_photo(403, DAY1 + 3, 888),
                TestMsg::album_photo(402, DAY1 + 2, 888),
                TestMsg::album_photo(401, DAY1 + 1, 888),
            ],
        );
        assert_eq!(list.len(), 2); // [Album([401, 402, 403]), DayDivider(DAY1)]

        // Delete middle photo (402) -> shrinks album to [401, 403]
        let old = list.len();
        let c1 = remove_message_by_id(&mut list, 402);
        assert_atomic_change(old, list.len(), c1);
        assert_eq!(c1, Some((0, 1, 1)));
        assert_eq!(
            list[0].as_album().unwrap().iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![401, 403]
        );
        assert_eq!(find_position_by_id(&list, 402), None);
        assert_eq!(find_position_by_id(&list, 401), Some(0));
        assert_eq!(find_position_by_id(&list, 403), Some(0));

        // Delete 403 -> unwraps 1-item album back to a regular Message(401)
        let old = list.len();
        let c2 = remove_message_by_id(&mut list, 403);
        assert_atomic_change(old, list.len(), c2);
        assert_eq!(c2, Some((0, 1, 1)));
        assert_eq!(list[0].as_message().unwrap().id, 401);
        assert!(list[0].as_album().is_none());

        // Delete 401 -> removes Message(401) AND orphaned DayDivider(DAY1)
        let old = list.len();
        let c3 = remove_message_by_id(&mut list, 401);
        assert_atomic_change(old, list.len(), c3);
        assert_eq!(c3, Some((0, 2, 0)));
        assert!(list.is_empty());
    }

    #[test]
    fn remove_unknown_id_is_noop() {
        let mut list: VecDeque<TestEntry> = VecDeque::new();
        let _ = push_front_item(&mut list, TestMsg::text(1, DAY1));
        assert!(remove_message_by_id(&mut list, 999).is_none());
        assert_eq!(list.len(), 2);
    }
}
