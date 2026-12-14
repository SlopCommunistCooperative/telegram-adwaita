use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct Selection {
        pub(super) model: RefCell<Option<gio::ListModel>>,
        pub(super) selected_chat: glib::WeakRef<model::Chat>,
        pub(super) hide_selection: Cell<bool>,
        pub(super) item_position: Cell<u32>,
        pub(super) signal_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Selection {
        const NAME: &'static str = "PaplSidebarSelection";
        type Type = super::Selection;
        type Interfaces = (gio::ListModel, gtk::SelectionModel);
    }

    impl ObjectImpl for Selection {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gio::ListModel>("model")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<glib::Object>("selected-chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("hide-selection")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "model" => obj.set_model(value.get().unwrap()),
                "selected-chat" => obj.set_selected_chat(value.get().unwrap()),
                "hide-selection" => obj.set_hide_selection(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "model" => obj.model().to_value(),
                "selected-chat" => obj.selected_chat().to_value(),
                "hide-selection" => obj.hide_selection().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.item_position.set(gtk::INVALID_LIST_POSITION)
        }

        fn dispose(&self) {
            self.obj().disconnect_model_signal();
        }
    }

    impl ListModelImpl for Selection {
        fn item_type(&self) -> glib::Type {
            model::ChatListItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.model
                .borrow()
                .as_ref()
                .map(|m| m.n_items())
                .unwrap_or_default()
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.model.borrow().as_ref().and_then(|m| m.item(position))
        }
    }

    impl SelectionModelImpl for Selection {
        fn is_selected(&self, position: u32) -> bool {
            let item_position = self.item_position.get();
            if self.obj().hide_selection() || item_position == gtk::INVALID_LIST_POSITION {
                return false;
            }

            position == item_position
        }

        fn selection_in_range(&self, _position: u32, _n_items: u32) -> gtk::Bitset {
            let result = gtk::Bitset::new_empty();
            let item_position = self.item_position.get();
            if !self.obj().hide_selection() && item_position != gtk::INVALID_LIST_POSITION {
                result.add(item_position);
            }

            result
        }
    }
}

glib::wrapper! {
    // TODO: This is basically https://gitlab.gnome.org/GNOME/libadwaita/-/merge_requests/504,
    // so when that selection model will arrive in libadwaita we should use that instead
    pub(crate) struct Selection(ObjectSubclass<imp::Selection>)
        @implements gio::ListModel, gtk::SelectionModel;
}

impl Selection {
    fn find_item_position(&self, chat: &model::Chat, start_pos: u32, end_pos: u32) -> u32 {
        if let Some(model) = self.model() {
            for pos in start_pos..end_pos {
                if let Some(item) = model.item(pos).and_downcast_ref::<model::ChatListItem>() {
                    if item.chat().as_ref() == Some(chat) {
                        return pos;
                    }
                }
            }
        }

        gtk::INVALID_LIST_POSITION
    }

    fn model_items_changed(&self, position: u32, removed: u32, added: u32) {
        let imp = self.imp();
        let item_position = imp.item_position.get();

        if let Some(selected_item) = self.selected_chat() {
            if item_position == gtk::INVALID_LIST_POSITION {
                // Maybe the item got newly added
                imp.item_position.set(self.find_item_position(
                    &selected_item,
                    position,
                    position + added,
                ));
            } else if item_position < position {
                // Nothing to do, position stays the same
            } else if item_position < position + removed {
                imp.item_position.set(self.find_item_position(
                    &selected_item,
                    position,
                    position + added,
                ));
            } else {
                imp.item_position
                    .set((item_position as i64 + (added as i64 - removed as i64)).max(0) as u32);
            }
        }

        self.items_changed(position, removed, added);
    }

    fn disconnect_model_signal(&self) {
        if let Some(model) = self.model() {
            if let Some(handler) = self.imp().signal_handler.take() {
                model.disconnect(handler);
            }
        }
    }

    pub(crate) fn model(&self) -> Option<gio::ListModel> {
        self.imp().model.borrow().clone()
    }

    pub(crate) fn set_model(&self, model: Option<gio::ListModel>) {
        if self.model() == model {
            return;
        }

        let n_items_before = self.n_items();
        self.disconnect_model_signal();

        let imp = self.imp();
        let n_items = if let Some(ref model) = model {
            let handler = model.connect_items_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, p, r, a| {
                    obj.model_items_changed(p, r, a);
                }
            ));
            imp.signal_handler.replace(Some(handler));

            model.n_items()
        } else {
            0
        };

        imp.model.replace(model);

        self.items_changed(0, n_items_before, n_items);

        self.notify("model");
    }

    pub(crate) fn selected_chat(&self) -> Option<model::Chat> {
        self.imp().selected_chat.upgrade()
    }

    fn set_selected_item_internal(&self, item: Option<&model::Chat>, position: u32) {
        let imp = self.imp();

        imp.selected_chat.set(item);

        let old_position = imp.item_position.get();
        imp.item_position.set(position);

        if !self.hide_selection() {
            if let Some((start, count)) =
                compute_selection_changed_range(old_position, position, self.n_items())
            {
                self.selection_changed(start, count);
            }
        }

        self.notify("selected-chat");
    }

    pub(crate) fn set_selected_chat(&self, selected_chat: Option<&model::Chat>) {
        let position = selected_chat
            .as_ref()
            .map(|i| self.find_item_position(i, 0, self.n_items()))
            .unwrap_or(gtk::INVALID_LIST_POSITION);

        self.set_selected_item_internal(selected_chat, position);
    }

    pub(crate) fn set_selected_position(&self, position: u32) {
        let chat = self
            .item(position)
            .and_downcast::<model::ChatListItem>()
            .and_then(|item| item.chat());
        self.set_selected_item_internal(chat.as_ref(), position);
    }

    pub(crate) fn hide_selection(&self) -> bool {
        self.imp().hide_selection.get()
    }

    pub(crate) fn set_hide_selection(&self, hide_selection: bool) {
        if self.hide_selection() == hide_selection {
            return;
        }

        let imp = self.imp();

        imp.hide_selection.set(hide_selection);
        self.notify("hide-selection");

        let item_position = imp.item_position.get();
        let n_items = self.n_items();
        if item_position != gtk::INVALID_LIST_POSITION && item_position < n_items {
            self.selection_changed(item_position, 1);
        }
    }
}

fn compute_selection_changed_range(
    old_position: u32,
    position: u32,
    n_items: u32,
) -> Option<(u32, u32)> {
    if n_items == 0
        || (old_position == gtk::INVALID_LIST_POSITION && position == gtk::INVALID_LIST_POSITION)
    {
        return None;
    }

    if old_position == gtk::INVALID_LIST_POSITION {
        (position < n_items).then_some((position, 1))
    } else if position == gtk::INVALID_LIST_POSITION {
        Some((old_position.min(n_items - 1), 1))
    } else if position < old_position {
        (position < n_items).then(|| {
            let count = (old_position - position + 1).min(n_items - position);
            (position, count)
        })
    } else {
        (old_position < n_items).then(|| {
            let count = (position - old_position + 1).min(n_items - old_position);
            (old_position, count)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_model_does_not_underflow() {
        assert_eq!(
            compute_selection_changed_range(0, gtk::INVALID_LIST_POSITION, 0),
            None
        );
        assert_eq!(
            compute_selection_changed_range(gtk::INVALID_LIST_POSITION, 0, 0),
            None
        );
        assert_eq!(
            compute_selection_changed_range(3, 1, 0),
            None
        );
    }

    #[test]
    fn valid_transitions_clamp_to_model_bounds() {
        assert_eq!(
            compute_selection_changed_range(gtk::INVALID_LIST_POSITION, 2, 5),
            Some((2, 1))
        );
        assert_eq!(
            compute_selection_changed_range(10, gtk::INVALID_LIST_POSITION, 3),
            Some((2, 1))
        );
        assert_eq!(compute_selection_changed_range(5, 2, 4), Some((2, 2)));
        assert_eq!(compute_selection_changed_range(1, 3, 5), Some((1, 3)));
    }
}
