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
