use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::config;
use crate::model;
use crate::types::ChatId;
use crate::utils;

#[derive(Debug, Default, Clone, Copy, PartialEq, glib::Enum)]
#[enum_type(name = "ChatListType")]
pub(crate) enum ChatListType {
    #[default]
    Main,
    Archive,
    Folder,
}
impl From<ChatListType> for Option<tdlib::enums::ChatList> {
    fn from(list_type: ChatListType) -> Self {
        match list_type {
            ChatListType::Main => None,
            ChatListType::Archive => Some(tdlib::enums::ChatList::Archive),
            ChatListType::Folder => Some(tdlib::enums::ChatList::Folder(
                tdlib::types::ChatListFolder { chat_folder_id: 0 },
            )),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ChatList)]
    pub(crate) struct ChatList {
        pub(super) list: RefCell<OrderedChatList<model::ChatListItem>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) list_type: RefCell<model::BoxedChatListType>,
        #[property(get, set)]
        pub(super) icon: RefCell<String>,
        #[property(get, set)]
        pub(super) title: RefCell<String>,
        pub(super) unread_total: Cell<i32>,
        pub(super) unread_unmuted: Cell<i32>,
        pub(super) unread_message_total: Cell<i32>,
        pub(super) unread_message_unmuted: Cell<i32>,
        pub(super) include_muted: Cell<bool>,
        pub(super) is_fetching: Cell<bool>,
        pub(super) all_loaded: Cell<bool>,
        pub(super) settings: OnceCell<gio::Settings>,
        pub(super) settings_handler: RefCell<Option<glib::SignalHandlerId>>,
        #[property(get)]
        pub(super) unread_chat_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_total_chat_count: Cell<i32>,
        #[property(get)]
        pub(super) has_unmuted_unread: Cell<bool>,
        #[property(get)]
        pub(super) unread_message_count: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatList {
        const NAME: &'static str = "ChatList";
        type Type = super::ChatList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatList {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                Self::derived_properties()
                    .iter()
                    .cloned()
                    .chain(Some(
                        glib::ParamSpecUInt::builder("len").read_only().build(),
                    ))
                    .collect::<Vec<_>>()
            })
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "len" => self.obj().len().to_value(),
                _ => self.derived_property(id, pspec),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();
            obj.connect_items_changed(|obj, _, _, _| obj.notify("len"));

            if let Some(schema) = gio::SettingsSchemaSource::default()
                .and_then(|src| src.lookup(config::APP_ID, true))
            {
                if schema.has_key("unread-badge-include-muted") {
                    let settings = gio::Settings::new(config::APP_ID);
                    self.include_muted
                        .set(settings.boolean("unread-badge-include-muted"));

                    let handler_id = settings.connect_changed(
                        Some("unread-badge-include-muted"),
                        clone!(
                            #[weak]
                            obj,
                            move |s, _| {
                                obj.set_include_muted(s.boolean("unread-badge-include-muted"));
                            }
                        ),
                    );
                    self.settings_handler.replace(Some(handler_id));
                    let _ = self.settings.set(settings);
                }
            }
        }

        fn dispose(&self) {
            if let (Some(settings), Some(handler_id)) =
                (self.settings.get(), self.settings_handler.borrow_mut().take())
            {
                settings.disconnect(handler_id);
            }
        }
    }

    impl ListModelImpl for ChatList {
        fn item_type(&self) -> glib::Type {
            model::ChatListItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|c| c.upcast_ref())
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatList(ObjectSubclass<imp::ChatList>)
        @implements gio::ListModel;
}

impl ChatList {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        list_type: tdlib::enums::ChatList,
    ) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("list-type", model::BoxedChatListType(list_type))
            .build()
    }

    pub(crate) fn len(&self) -> u32 {
        self.n_items()
    }

    #[allow(dead_code)]
    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    pub(crate) fn fetch(&self) {
        let imp = self.imp();
        if imp.is_fetching.get() || imp.all_loaded.get() {
            return;
        }
        imp.is_fetching.set(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                loop {
                    let Some(session) = obj.session() else {
                        obj.imp().is_fetching.set(false);
                        return;
                    };
                    let client_id = session.client_id();
                    if client_id == 0 || session.client().is_none() {
                        obj.imp().is_fetching.set(false);
                        return;
                    }
                    match tdlib::functions::load_chats(Some(obj.list_type().0), 50, client_id).await
                    {
                        Ok(()) => continue,
                        Err(err) => {
                            // Error 404 means that all chats in this chat list have been loaded.
                            if err.code == 404 {
                                obj.imp().all_loaded.set(true);
                            } else {
                                log::warn!(
                                    "Received an error for LoadChats ({:?}): {} {}",
                                    obj.list_type().0,
                                    err.code,
                                    err.message
                                );
                            }
                            obj.imp().is_fetching.set(false);
                            return;
                        }
                    }
                }
            }
        ));
    }

    pub(crate) fn ensure_loaded(&self) {
        if !self.imp().all_loaded.get() {
            self.fetch();
        }
    }

    pub(crate) fn reset_and_fetch(&self) {
        self.imp().all_loaded.set(false);
        self.fetch();
    }

    pub(crate) fn update_chat_position(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        let chat_id = chat.id();
        let imp = self.imp();

        let existing_item = {
            let list = imp.list.borrow();
            list.get_by_chat_id(chat_id).cloned()
        };

        match existing_item {
            Some(item) => {
                if position.order == 0 {
                    let removed_pos = imp.list.borrow_mut().remove(chat_id).map(|(pos, _)| pos);
                    if let Some(pos) = removed_pos {
                        self.items_changed(pos as u32, 1, 0);
                    }
                    return;
                }

                // Update item properties before re-ranking so signal observers see
                // consistent state without holding a mutable borrow on `imp.list`.
                item.update(position);

                let mut list = imp.list.borrow_mut();
                let Some(old_pos) = list.index_of(chat_id) else {
                    return;
                };

                if list.can_stay_in_place(old_pos, chat_id, position.order) {
                    list.set_order(old_pos, position.order);
                    return;
                }

                if let Some((removed_pos, removed_item)) = list.remove(chat_id) {
                    drop(list);
                    self.items_changed(removed_pos as u32, 1, 0);

                    let insert_pos = imp
                        .list
                        .borrow_mut()
                        .insert(chat_id, position.order, removed_item);
                    self.items_changed(insert_pos as u32, 0, 1);
                }
            }
            None => {
                if position.order == 0 {
                    return;
                }

                let item = model::ChatListItem::new(chat, position);
                let insert_pos = imp.list.borrow_mut().insert(chat_id, position.order, item);
                self.items_changed(insert_pos as u32, 0, 1);
            }
        }
    }

    pub(crate) fn update_unread_chat_counts(&self, total: i32, unmuted: i32) {
        let imp = self.imp();
        imp.unread_total.set(total);
        imp.unread_unmuted.set(unmuted);
        self.refresh_effective_unread_counts();
    }

    pub(crate) fn update_unread_message_counts(&self, total: i32, unmuted: i32) {
        let imp = self.imp();
        imp.unread_message_total.set(total);
        imp.unread_message_unmuted.set(unmuted);
        self.refresh_effective_unread_counts();
    }

    fn set_include_muted(&self, include_muted: bool) {
        if self.imp().include_muted.get() == include_muted {
            return;
        }
        self.imp().include_muted.set(include_muted);
        self.refresh_effective_unread_counts();
    }

    fn refresh_effective_unread_counts(&self) {
        let imp = self.imp();
        let include_muted = imp.include_muted.get();
        let total_chats = imp.unread_total.get();
        let unmuted_chats = imp.unread_unmuted.get();
        let effective_chats = effective_unread_count(include_muted, total_chats, unmuted_chats);
        if imp.unread_chat_count.get() != effective_chats {
            imp.unread_chat_count.set(effective_chats);
            self.notify_unread_chat_count();
        }

        if imp.unread_total_chat_count.get() != total_chats {
            imp.unread_total_chat_count.set(total_chats);
            self.notify_unread_total_chat_count();
        }

        let has_unmuted = unmuted_chats > 0;
        if imp.has_unmuted_unread.get() != has_unmuted {
            imp.has_unmuted_unread.set(has_unmuted);
            self.notify_has_unmuted_unread();
        }

        let effective_messages = effective_unread_count(
            include_muted,
            imp.unread_message_total.get(),
            imp.unread_message_unmuted.get(),
        );
        if imp.unread_message_count.get() != effective_messages {
            imp.unread_message_count.set(effective_messages);
            self.notify_unread_message_count();
        }
    }

    pub(crate) async fn delete(&self) -> anyhow::Result<()> {
        match self.list_type().0 {
            tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder { chat_folder_id }) => {
                let Some(session) = self.session() else {
                    return Err(anyhow::Error::msg(gettext("Session is no longer active.")));
                };
                let client_id = session.client_id();
                if client_id == 0 || session.client().is_none() {
                    return Err(anyhow::Error::msg(gettext("Session is no longer active.")));
                }
                tdlib::functions::delete_chat_folder(chat_folder_id, Vec::new(), client_id)
                    .await
                    .map_err(|e| anyhow::Error::msg(e.message))
            }
            _ => Err(anyhow::Error::msg(gettext("Only folders can be deleted."))),
        }
    }
}

fn effective_unread_count(include_muted: bool, total: i32, unmuted: i32) -> i32 {
    if include_muted {
        total
    } else {
        unmuted
    }
}

#[derive(Debug, Clone)]
struct ChatListEntry<T> {
    chat_id: ChatId,
    order: i64,
    item: T,
}

impl<T> ChatListEntry<T> {
    fn key(&self) -> (i64, ChatId) {
        (self.order, self.chat_id)
    }
}

fn cmp_desc(a: (i64, ChatId), b: (i64, ChatId)) -> Ordering {
    b.cmp(&a)
}

#[derive(Debug)]
struct OrderedChatList<T> {
    items: Vec<ChatListEntry<T>>,
    positions: HashMap<ChatId, usize>,
}

impl<T> Default for OrderedChatList<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            positions: HashMap::new(),
        }
    }
}

impl<T> OrderedChatList<T> {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn get(&self, position: usize) -> Option<&T> {
        self.items.get(position).map(|entry| &entry.item)
    }

    fn index_of(&self, chat_id: ChatId) -> Option<usize> {
        self.positions.get(&chat_id).copied()
    }

    fn get_by_chat_id(&self, chat_id: ChatId) -> Option<&T> {
        self.index_of(chat_id)
            .and_then(|idx| self.items.get(idx))
            .map(|entry| &entry.item)
    }

    fn can_stay_in_place(&self, idx: usize, chat_id: ChatId, new_order: i64) -> bool {
        let new_key = (new_order, chat_id);
        let after_prev = idx == 0 || cmp_desc(self.items[idx - 1].key(), new_key) == Ordering::Less;
        let before_next = idx + 1 >= self.items.len()
            || cmp_desc(new_key, self.items[idx + 1].key()) == Ordering::Less;
        after_prev && before_next
    }

    fn set_order(&mut self, idx: usize, order: i64) {
        if let Some(entry) = self.items.get_mut(idx) {
            entry.order = order;
        }
    }

    fn refresh_positions_from(&mut self, start: usize) {
        for idx in start..self.items.len() {
            self.positions.insert(self.items[idx].chat_id, idx);
        }
    }

    fn insert(&mut self, chat_id: ChatId, order: i64, item: T) -> usize {
        // Guard against duplicate chat IDs by removing any stale entry first.
        if self.positions.contains_key(&chat_id) {
            self.remove(chat_id);
        }

        let target = (order, chat_id);
        let idx = match self
            .items
            .binary_search_by(|probe| cmp_desc(probe.key(), target))
        {
            Ok(idx) | Err(idx) => idx,
        };

        self.items
            .insert(idx, ChatListEntry { chat_id, order, item });
        self.refresh_positions_from(idx);
        idx
    }

    fn remove(&mut self, chat_id: ChatId) -> Option<(usize, T)> {
        let idx = self.positions.remove(&chat_id)?;
        let entry = self.items.remove(idx);
        self.refresh_positions_from(idx);
        Some((idx, entry.item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct DummyItem {
        chat_id: ChatId,
        is_pinned: bool,
    }

    /// Mirrors `ChatList::update_chat_position` while recording emitted
    /// `(pos, removed, added)` changes and asserting synchronous `ListModel` invariants.
    fn apply_update(
        list: &mut OrderedChatList<DummyItem>,
        chat_id: ChatId,
        order: i64,
        is_pinned: bool,
        events: &mut Vec<(u32, u32, u32)>,
    ) {
        let mut emit = |old_len: usize, new_len: usize, pos: usize, removed: u32, added: u32| {
            assert_eq!(
                old_len - removed as usize + added as usize,
                new_len,
                "items_changed invariant violated"
            );
            events.push((pos as u32, removed, added));
        };

        if let Some(old_pos) = list.index_of(chat_id) {
            if order == 0 {
                let old_len = list.len();
                let (pos, _) = list.remove(chat_id).unwrap();
                emit(old_len, list.len(), pos, 1, 0);
                return;
            }

            list.items[old_pos].item.is_pinned = is_pinned;
            if list.can_stay_in_place(old_pos, chat_id, order) {
                list.set_order(old_pos, order);
                return;
            }

            let old_len = list.len();
            let (removed_pos, item) = list.remove(chat_id).unwrap();
            emit(old_len, list.len(), removed_pos, 1, 0);

            let mid_len = list.len();
            let insert_pos = list.insert(chat_id, order, item);
            emit(mid_len, list.len(), insert_pos, 0, 1);
        } else if order != 0 {
            let old_len = list.len();
            let insert_pos = list.insert(chat_id, order, DummyItem { chat_id, is_pinned });
            emit(old_len, list.len(), insert_pos, 0, 1);
        }
    }

    fn assert_consistent(list: &OrderedChatList<DummyItem>) {
        assert_eq!(list.positions.len(), list.items.len());
        for (idx, entry) in list.items.iter().enumerate() {
            assert_eq!(list.positions.get(&entry.chat_id), Some(&idx));
            assert_eq!(list.get(idx), Some(&entry.item));
            if idx > 0 {
                assert_eq!(
                    cmp_desc(list.items[idx - 1].key(), entry.key()),
                    Ordering::Less,
                    "list not strictly sorted descending at index {idx}"
                );
            }
        }
    }

    #[test]
    fn sorts_descending_by_order_and_breaks_ties_by_descending_chat_id() {
        let mut list = OrderedChatList::default();
        let mut events = Vec::new();

        apply_update(&mut list, 10, 100, false, &mut events);
        apply_update(&mut list, 30, 100, false, &mut events);
        apply_update(&mut list, 20, 100, false, &mut events);
        apply_update(&mut list, 5, 200, true, &mut events);
        apply_update(&mut list, 99, 50, false, &mut events);

        assert_consistent(&list);
        let ordered_ids: Vec<ChatId> = (0..list.len())
            .map(|i| list.get(i).unwrap().chat_id)
            .collect();
        assert_eq!(ordered_ids, vec![5, 30, 20, 10, 99]);
        assert_eq!(
            events,
            vec![(0, 0, 1), (0, 0, 1), (1, 0, 1), (0, 0, 1), (4, 0, 1)]
        );
    }

    #[test]
    fn order_zero_never_inserts_absent_chat_and_removes_present_chat() {
        let mut list = OrderedChatList::default();
        let mut events = Vec::new();

        // Absent chat with order == 0 must be a complete no-op.
        apply_update(&mut list, 42, 0, false, &mut events);
        assert_eq!(list.len(), 0);
        assert!(events.is_empty());

        apply_update(&mut list, 1, 100, false, &mut events);
        apply_update(&mut list, 2, 200, false, &mut events);
        apply_update(&mut list, 3, 50, false, &mut events);
        events.clear();

        // Present chat with order == 0 is removed cleanly.
        apply_update(&mut list, 1, 0, false, &mut events);
        assert_consistent(&list);
        assert_eq!(events, vec![(1, 1, 0)]);
        assert_eq!(
            (0..list.len())
                .map(|i| list.get(i).unwrap().chat_id)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn rank_stable_update_emits_no_items_changed_and_updates_item() {
        let mut list = OrderedChatList::default();
        let mut events = Vec::new();

        apply_update(&mut list, 1, 300, false, &mut events);
        apply_update(&mut list, 2, 200, false, &mut events);
        apply_update(&mut list, 3, 100, false, &mut events);
        events.clear();

        // Middle chat order increases to 250 and becomes pinned, but remains at index 1.
        apply_update(&mut list, 2, 250, true, &mut events);
        assert_consistent(&list);
        assert!(events.is_empty());
        assert!(list.get(1).unwrap().is_pinned);

        // Top chat order increases to 500, remains at index 0.
        apply_update(&mut list, 1, 500, true, &mut events);
        assert_consistent(&list);
        assert!(events.is_empty());

        // Bottom chat jumps to top (order 600): emits remove at 2 then insert at 0.
        apply_update(&mut list, 3, 600, false, &mut events);
        assert_consistent(&list);
        assert_eq!(events, vec![(2, 1, 0), (0, 0, 1)]);
        assert_eq!(
            (0..list.len())
                .map(|i| list.get(i).unwrap().chat_id)
                .collect::<Vec<_>>(),
            vec![3, 1, 2]
        );
    }

    #[test]
    fn effective_unread_count_respects_include_muted_setting() {
        assert_eq!(effective_unread_count(false, 12, 3), 3);
        assert_eq!(effective_unread_count(true, 12, 3), 12);
        assert_eq!(effective_unread_count(false, 5, 0), 0);
        assert_eq!(effective_unread_count(true, 5, 0), 5);
    }
}
