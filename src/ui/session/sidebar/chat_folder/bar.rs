use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Bar)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/sidebar/chat_folder/bar.ui")]
    pub(crate) struct Bar {
        pub(super) popover_menu: OnceCell<gtk::PopoverMenu>,
        pub(super) bound_rows: RefCell<Vec<glib::WeakRef<ui::SidebarChatFolderRow>>>,
        #[property(get, set)]
        pub(super) chat_folder_list: glib::WeakRef<model::ChatFolderList>,
        #[property(get, set)]
        pub(super) selected_chat_list: glib::WeakRef<model::ChatList>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) selection: TemplateChild<ui::SidebarChatFolderSelection>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Bar {
        const NAME: &'static str = "PaplSidebarChatFolderBar";
        type Type = super::Bar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("chatfolderbar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Bar {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn dispose(&self) {
            if let Some(popover_menu) = self.popover_menu.get() {
                popover_menu.unparent();
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for Bar {}

    #[gtk::template_callbacks]
    impl Bar {
        #[template_callback]
        fn on_notify_chat_folder_list(&self) {
            if let Some(folder_list) = self.obj().chat_folder_list() {
                let main_pos = folder_list.main_chat_list_position().max(0) as u32;
                let pos = main_pos.min(folder_list.n_items().saturating_sub(1));
                self.on_list_view_activated(pos);
            }
        }

        #[template_callback]
        fn on_notify_selected_chat_list(&self) {
            let selected = self.obj().selected_chat_list();
            if let Some(ref chat_list) = selected {
                chat_list.ensure_loaded();
            } else {
                self.on_notify_chat_folder_list();
            }
            self.sync_row_selection_states();
        }

        #[template_callback]
        fn on_scroll_vertical(
            &self,
            _dx: f64,
            dy: f64,
            _scroll: gtk::EventControllerScroll,
        ) -> glib::Propagation {
            let adj = self.scrolled_window.hadjustment();
            adj.set_value(adj.value() + dy * 25.0);

            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_gesture_click_button_3_pressed(gesture_click: &gtk::GestureClick) {
            gesture_click.set_state(gtk::EventSequenceState::Claimed);
        }

        #[template_callback]
        fn on_list_view_activated(&self, position: u32) {
            self.selection.select_item(position, true);
        }

        #[template_callback]
        fn on_signal_list_item_factory_setup(&self, list_item: &glib::Object) {
            let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
            list_item.set_selectable(false);
            let row = ui::SidebarChatFolderRow::new(&self.obj());
            let mut rows = self.bound_rows.borrow_mut();
            rows.retain(|w| w.upgrade().is_some());
            rows.push(row.downgrade());
            list_item.set_child(Some(&row));
        }

        #[template_callback]
        fn on_signal_list_item_factory_bind(&self, list_item: &glib::Object) {
            let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
            let chat_list = list_item.item().and_downcast::<model::ChatList>();
            let row = list_item
                .child()
                .and_downcast::<ui::SidebarChatFolderRow>()
                .unwrap();

            row.set_chat_list(chat_list.as_ref());
            let is_selected = chat_list.is_some() && chat_list == self.obj().selected_chat_list();
            row.set_selected(is_selected);
        }

        #[template_callback]
        fn on_signal_list_item_factory_unbind(&self, list_item: &glib::Object) {
            let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(row) = list_item.child().and_downcast::<ui::SidebarChatFolderRow>() {
                row.set_selected(false);
                row.set_chat_list(None::<&model::ChatList>);
            }
        }

        fn sync_row_selection_states(&self) {
            let selected = self.obj().selected_chat_list();
            let mut rows = self.bound_rows.borrow_mut();
            rows.retain(|weak| {
                let Some(row) = weak.upgrade() else {
                    return false;
                };
                let is_selected = selected.is_some() && row.chat_list() == selected;
                row.set_selected(is_selected);
                true
            });
        }
    }
}

glib::wrapper! {
    pub(crate) struct Bar(ObjectSubclass<imp::Bar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Bar {
    pub(crate) fn popover_menu(&self) -> gtk::PopoverMenu {
        self.imp()
            .popover_menu
            .get_or_init(|| {
                gtk::Builder::from_resource(
                    "/io/github/mrcook1e/TelegramAdwaita/ui/session/sidebar/chat_folder/row_menu.ui",
                )
                .object::<gtk::PopoverMenu>("popover_menu")
                .unwrap()
            })
            .to_owned()
    }
}
