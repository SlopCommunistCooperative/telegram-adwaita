mod bars;
mod loader;
mod reversed_list_model;
mod scroll;
mod selection;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::CompositeTemplate;

pub(crate) use self::selection::compute_bulk_delete_mode;
pub(crate) use self::selection::format_copied_messages_text;
pub(crate) use self::selection::BulkDeleteMode;
pub(crate) use self::selection::SelectionState;
use self::selection::extract_selectable_message_id;
use crate::expressions;
use crate::model;
use crate::ui;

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
        pub(super) has_more_older: Cell<bool>,
        pub(super) history_generation: Cell<u64>,
        pub(super) last_upper: Cell<f64>,
        pub(super) last_scroll_value: Cell<f64>,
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
            obj.setup_scroll_handlers();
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
                        let Some(_) = extract_selectable_message_id(list_item.item().as_ref())
                        else {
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

    pub(super) fn set_active_topic(&self, topic_id: Option<i32>) {
        let imp = self.imp();
        if imp.active_topic_id.get() == topic_id {
            return;
        }
        imp.history_generation
            .set(imp.history_generation.get().wrapping_add(1));
        imp.is_loading_messages.set(false);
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
}

fn list_item_history_row(list_item: &gtk::ListItem) -> Option<ui::ChatHistoryRow> {
    let container = list_item.child()?.downcast::<gtk::Box>().ok()?;
    container.last_child()?.downcast::<ui::ChatHistoryRow>().ok()
}
