use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gio::subclass::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::types::ChatFolderId;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ChatFolderList)]
    pub(crate) struct ChatFolderList {
        pub(super) list: RefCell<Vec<model::ChatList>>,
        pub(super) pending_unread_chat_counts: RefCell<HashMap<ChatFolderId, (i32, i32)>>,
        pub(super) pending_unread_message_counts: RefCell<HashMap<ChatFolderId, (i32, i32)>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) main_chat_list: glib::WeakRef<model::ChatList>,
        #[property(get)]
        pub(super) main_chat_list_position: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderList {
        const NAME: &'static str = "ChatFolderList";
        type Type = super::ChatFolderList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatFolderList {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                Self::derived_properties()
                    .iter()
                    .cloned()
                    .chain(Some(
                        glib::ParamSpecBoolean::builder("has-folders")
                            .read_only()
                            .build(),
                    ))
                    .collect::<Vec<_>>()
            })
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "has-folders" => self.obj().has_folders().to_value(),
                _ => self.derived_property(id, pspec),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj()
                .connect_items_changed(|obj, _, _, _| obj.notify("has-folders"));
        }
    }

    impl ListModelImpl for ChatFolderList {
        fn item_type(&self) -> glib::Type {
            model::ChatList::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32 + 1
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            let obj = self.obj();

            if obj.main_chat_list_position() == position as i32 {
                obj.main_chat_list().and_upcast()
            } else {
                self.list
                    .borrow()
                    .get(if (position as i32) < obj.main_chat_list_position() {
                        position
                    } else {
                        position - 1
                    } as usize)
                    .map(|item| item.upcast_ref())
                    .cloned()
            }
        }
    }

    impl ChatFolderList {
        pub(super) fn set_main_chat_list_position(&self, position: i32) {
            let obj = self.obj();
            if obj.main_chat_list_position() == position {
                return;
            }

            self.main_chat_list_position.set(position);
            let n = obj.n_items();
            if n > 0 {
                obj.items_changed(0, n, n);
            }
            obj.notify_main_chat_list_position();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderList(ObjectSubclass<imp::ChatFolderList>) @implements gio::ListModel;
}

impl From<&model::ClientStateSession> for ChatFolderList {
    fn from(session: &model::ClientStateSession) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("main-chat-list", session.main_chat_list())
            .build()
    }
}

impl ChatFolderList {
    pub(crate) fn has_folders(&self) -> bool {
        self.n_items() > 1
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    pub(crate) fn update_folder_unread_chat_counts(
        &self,
        id: ChatFolderId,
        total: i32,
        unmuted: i32,
    ) {
        if let Some(folder) = self.get_existing(id) {
            folder.update_unread_chat_counts(total, unmuted);
        } else {
            self.imp()
                .pending_unread_chat_counts
                .borrow_mut()
                .insert(id, (total, unmuted));
        }
    }

    pub(crate) fn update_folder_unread_message_counts(
        &self,
        id: ChatFolderId,
        total: i32,
        unmuted: i32,
    ) {
        if let Some(folder) = self.get_existing(id) {
            folder.update_unread_message_counts(total, unmuted);
        } else {
            self.imp()
                .pending_unread_message_counts
                .borrow_mut()
                .insert(id, (total, unmuted));
        }
    }

    pub(crate) fn get_existing(&self, id: ChatFolderId) -> Option<model::ChatList> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|chat_list| chat_list.list_type().chat_folder_id() == Some(id))
            .cloned()
    }

    pub(crate) fn get_or_create(&self, id: ChatFolderId) -> model::ChatList {
        let mut list = self.imp().list.borrow_mut();
        list.iter()
            .find(|chat_list| chat_list.list_type().chat_folder_id() == Some(id))
            .cloned()
            .unwrap_or_else(|| {
                let chat_list = model::ChatList::new(
                    &self.session_(),
                    tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder {
                        chat_folder_id: id,
                    }),
                );

                let folder_idx = list.len() as u32;
                list.push(chat_list.to_owned());

                drop(list);

                self.delegate_items_changed(folder_idx, 0, 1);

                chat_list
            })
    }

    fn internal_get_or_create(&self, id: ChatFolderId, position: u32) -> model::ChatList {
        let imp = self.imp();

        let mut list = imp.list.borrow_mut();

        match list
            .iter()
            .cloned()
            .enumerate()
            .find(|(_, chat_list)| chat_list.list_type().chat_folder_id() == Some(id))
        {
            Some((old_position, chat_list)) => {
                if position as usize != old_position {
                    list.remove(old_position);
                    drop(list);
                    self.delegate_items_changed(old_position as u32, 1, 0);

                    let mut order = imp.list.borrow_mut();
                    order.insert(position as usize, chat_list.clone());

                    drop(order);

                    self.delegate_items_changed(position, 0, 1);
                }

                chat_list
            }
            None => {
                let chat_list = model::ChatList::new(
                    &self.session_(),
                    tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder {
                        chat_folder_id: id,
                    }),
                );

                if let Some((total, unmuted)) =
                    imp.pending_unread_chat_counts.borrow_mut().remove(&id)
                {
                    chat_list.update_unread_chat_counts(total, unmuted);
                }
                if let Some((total, unmuted)) =
                    imp.pending_unread_message_counts.borrow_mut().remove(&id)
                {
                    chat_list.update_unread_message_counts(total, unmuted);
                }

                list.insert(position as usize, chat_list.to_owned());

                drop(list);

                self.delegate_items_changed(position, 0, 1);

                chat_list
            }
        }
    }

    fn delegate_items_changed(&self, position: u32, removed: u32, added: u32) {
        self.items_changed(
            map_folder_position(position, self.main_chat_list_position()),
            removed,
            added,
        );
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        if let tdlib::enums::Update::ChatFolders(update) = update {
            let imp = self.imp();

            let next_ids: Vec<ChatFolderId> =
                update.chat_folders.iter().map(|info| info.id).collect();
            let removed_positions = {
                let order = imp.list.borrow();
                let current_ids: Vec<Option<ChatFolderId>> = order
                    .iter()
                    .map(|chat_list| chat_list.list_type().chat_folder_id())
                    .collect();
                removed_positions_descending(&current_ids, &next_ids)
            };

            // Remove in reverse index order so earlier indices stay valid and each
            // `items_changed` emission observes `old_len - 1 == n_items()` synchronously.
            for position in removed_positions {
                imp.list.borrow_mut().remove(position);
                self.delegate_items_changed(position as u32, 1, 0);
            }

            update
                .chat_folders
                .into_iter()
                .enumerate()
                .for_each(|(position, info)| {
                    let chat_list = self.internal_get_or_create(info.id, position as u32);

                    chat_list.set_title(info.name.text.text.as_str());
                    chat_list.set_icon(info.icon.name.as_str());
                    // TDLib loads folder chat lists lazily; explicitly load each folder
                    // (and re-fetch when folders change) so Groups / Channels / Bots populate.
                    chat_list.reset_and_fetch();
                });

            imp.set_main_chat_list_position(update.main_chat_list_position);
        }
    }
}

fn map_folder_position(position: u32, main_chat_list_position: i32) -> u32 {
    if (position as i32) < main_chat_list_position {
        position
    } else {
        position + 1
    }
}

fn removed_positions_descending(
    current_ids: &[Option<ChatFolderId>],
    next_ids: &[ChatFolderId],
) -> Vec<usize> {
    current_ids
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, old_id)| match old_id {
            Some(id) => !next_ids.contains(id),
            None => true,
        })
        .map(|(position, _)| position)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_removals<F>(
        folders: &mut Vec<ChatFolderId>,
        next_ids: &[ChatFolderId],
        main_pos: i32,
        mut emit: F,
    ) where
        F: FnMut(u32, u32, u32, usize, usize),
    {
        let current_ids: Vec<Option<ChatFolderId>> = folders.iter().map(|&id| Some(id)).collect();
        let positions = removed_positions_descending(&current_ids, next_ids);
        for pos in positions {
            let old_len = folders.len() + 1;
            folders.remove(pos);
            let new_len = folders.len() + 1;
            let mapped = map_folder_position(pos as u32, main_pos);
            emit(mapped, 1, 0, old_len, new_len);
        }
    }

    #[test]
    fn multi_removal_removes_all_missing_folders_without_index_shift() {
        let mut folders = vec![10, 20, 30, 40, 50];
        let next = vec![20, 40];
        let mut events = Vec::new();

        apply_removals(&mut folders, &next, 0, |pos, rem, add, old_len, new_len| {
            assert_eq!(old_len - rem as usize + add as usize, new_len);
            events.push((pos, rem, add));
        });

        assert_eq!(folders, vec![20, 40]);
        // Removed indices 4 (50), 2 (30), 0 (10), shifted +1 because main_pos == 0.
        assert_eq!(events, vec![(5, 1, 0), (3, 1, 0), (1, 1, 0)]);
    }

    #[test]
    fn multi_removal_adjacent_and_all_folders() {
        let mut folders = vec![1, 2, 3, 4];
        let mut events = Vec::new();

        // Remove two adjacent leading folders while main_pos is 2.
        apply_removals(&mut folders, &[3, 4], 2, |pos, rem, add, old_len, new_len| {
            assert_eq!(old_len - rem as usize + add as usize, new_len);
            events.push((pos, rem, add));
        });
        assert_eq!(folders, vec![3, 4]);
        assert_eq!(events, vec![(1, 1, 0), (0, 1, 0)]);

        // Remove all remaining folders.
        events.clear();
        apply_removals(&mut folders, &[], 0, |pos, rem, add, old_len, new_len| {
            assert_eq!(old_len - rem as usize + add as usize, new_len);
            events.push((pos, rem, add));
        });
        assert!(folders.is_empty());
        assert_eq!(events, vec![(2, 1, 0), (1, 1, 0)]);
    }
}
