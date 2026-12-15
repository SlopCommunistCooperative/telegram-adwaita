use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::gdk;
use gtk::glib;

use crate::model;
use crate::utils;

const SEARCH_DEBOUNCE_MS: u64 = 300;
const SEARCH_PAGE_LIMIT: i32 = 50;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatSearchBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) search_bar: gtk::SearchBar,
        pub(super) search_entry: gtk::SearchEntry,
        pub(super) count_label: gtk::Label,
        pub(super) prev_button: gtk::Button,
        pub(super) next_button: gtk::Button,
        pub(super) debounce_timer: RefCell<Option<glib::SourceId>>,
        pub(super) search_generation: Cell<u64>,
        pub(super) message_ids: RefCell<Vec<i64>>,
        pub(super) current_index: Cell<usize>,
        pub(super) total_count: Cell<i32>,
        pub(super) next_from_message_id: Cell<i64>,
        pub(super) is_loading_more: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatSearchBar {
        const NAME: &'static str = "PaplChatSearchBar";
        type Type = super::ChatSearchBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ChatSearchBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("jump-to-message")
                    .param_types([i64::static_type()])
                    .build()]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("search-mode-enabled")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.set_chat(value.get::<Option<model::Chat>>().unwrap().as_ref()),
                "search-mode-enabled" => obj.set_search_mode(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "search-mode-enabled" => obj.is_search_mode().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let Some(timer) = self.debounce_timer.take() {
                timer.remove();
            }
        }
    }

    impl WidgetImpl for ChatSearchBar {}
    impl BinImpl for ChatSearchBar {}
}

glib::wrapper! {
    pub(crate) struct ChatSearchBar(ObjectSubclass<imp::ChatSearchBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatSearchBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatSearchBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .build();

        imp.search_entry.set_hexpand(true);
        imp.search_entry
            .set_placeholder_text(Some(&gettext("Search in chat…")));

        imp.count_label.set_single_line_mode(true);
        imp.count_label.set_width_chars(7);
        imp.count_label.set_xalign(0.5);
        imp.count_label.add_css_class("dim-label");
        imp.count_label.add_css_class("caption");
        imp.count_label.add_css_class("numeric");

        imp.prev_button.set_icon_name("go-up-symbolic");
        imp.prev_button
            .set_tooltip_text(Some(&gettext("Previous match")));
        imp.prev_button.add_css_class("flat");
        imp.prev_button.set_sensitive(false);

        imp.next_button.set_icon_name("go-down-symbolic");
        imp.next_button
            .set_tooltip_text(Some(&gettext("Next match")));
        imp.next_button.add_css_class("flat");
        imp.next_button.set_sensitive(false);

        let nav_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["linked"])
            .build();
        nav_box.append(&imp.prev_button);
        nav_box.append(&imp.next_button);

        container.append(&imp.search_entry);
        container.append(&imp.count_label);
        container.append(&nav_box);

        imp.search_bar.set_child(Some(&container));
        imp.search_bar.connect_entry(&imp.search_entry);
        imp.search_bar.set_show_close_button(true);

        self.set_child(Some(&imp.search_bar));

        // Close on Escape from the entry or search bar
        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    obj.set_search_mode(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        imp.search_entry.add_controller(key_controller);

        imp.search_bar.connect_search_mode_enabled_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |bar| {
                let enabled = bar.is_search_mode();
                if enabled {
                    obj.imp().search_entry.grab_focus();
                } else {
                    obj.reset_results();
                    obj.imp().search_entry.set_text("");
                }
                obj.notify("search-mode-enabled");
            }
        ));

        imp.search_entry.connect_search_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.schedule_search();
            }
        ));

        imp.search_entry.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.select_older_match();
            }
        ));

        imp.prev_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.select_older_match();
            }
        ));

        imp.next_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.select_newer_match();
            }
        ));
    }

    pub(crate) fn search_bar(&self) -> &gtk::SearchBar {
        &self.imp().search_bar
    }

    #[allow(dead_code)]
    pub(crate) fn set_key_capture_widget(&self, widget: Option<&impl IsA<gtk::Widget>>) {
        self.imp().search_bar.set_key_capture_widget(widget);
    }

    pub(crate) fn is_search_mode(&self) -> bool {
        self.imp().search_bar.is_search_mode()
    }

    pub(crate) fn set_search_mode(&self, enabled: bool) {
        self.imp().search_bar.set_search_mode(enabled);
        if enabled {
            self.imp().search_entry.grab_focus();
        }
    }

    pub(crate) fn toggle_search_mode(&self) {
        self.set_search_mode(!self.is_search_mode());
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        self.imp().chat.set(chat);
        self.imp().topic_id.replace(None);
        self.reset_results();
        if self.is_search_mode() {
            self.set_search_mode(false);
        }
        self.notify("chat");
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        if *self.imp().topic_id.borrow() == topic_id {
            return;
        }
        self.imp().topic_id.replace(topic_id);
        if self.is_search_mode() && !self.imp().search_entry.text().trim().is_empty() {
            self.schedule_search();
        }
    }

    fn reset_results(&self) {
        let imp = self.imp();
        if let Some(timer) = imp.debounce_timer.take() {
            timer.remove();
        }
        imp.search_generation
            .set(imp.search_generation.get().wrapping_add(1));
        imp.message_ids.borrow_mut().clear();
        imp.current_index.set(0);
        imp.total_count.set(0);
        imp.next_from_message_id.set(0);
        imp.is_loading_more.set(false);
        imp.count_label.set_text("");
        imp.prev_button.set_sensitive(false);
        imp.next_button.set_sensitive(false);
    }

    fn schedule_search(&self) {
        let imp = self.imp();
        if let Some(timer) = imp.debounce_timer.take() {
            timer.remove();
        }

        let query = imp.search_entry.text().trim().to_string();
        if query.is_empty() {
            self.reset_results();
            return;
        }

        let timer = glib::timeout_add_local_once(
            Duration::from_millis(SEARCH_DEBOUNCE_MS),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().debounce_timer.replace(None);
                    obj.run_search(query);
                }
            ),
        );
        imp.debounce_timer.replace(Some(timer));
    }

    fn run_search(&self, query: String) {
        let Some(chat) = self.chat() else {
            return;
        };

        let imp = self.imp();
        let gen = imp.search_generation.get().wrapping_add(1);
        imp.search_generation.set(gen);
        imp.message_ids.borrow_mut().clear();
        imp.current_index.set(0);
        imp.total_count.set(0);
        imp.next_from_message_id.set(0);
        imp.is_loading_more.set(false);

        let chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    topic_id,
                    query,
                    None,
                    0,
                    0,
                    SEARCH_PAGE_LIMIT,
                    None,
                    client_id,
                )
                .await;

                let imp = obj.imp();
                if imp.search_generation.get() != gen {
                    return;
                }

                match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                        let ids: Vec<i64> = found.messages.into_iter().map(|m| m.id).collect();
                        let total = if found.total_count >= 0 {
                            found.total_count.max(ids.len() as i32)
                        } else {
                            ids.len() as i32
                        };

                        *imp.message_ids.borrow_mut() = ids;
                        imp.total_count.set(total);
                        imp.next_from_message_id.set(found.next_from_message_id);
                        imp.current_index.set(0);

                        obj.update_counter_and_emit();
                    }
                    Err(e) => {
                        log::warn!("In-chat search failed: {e:?}");
                        obj.update_counter_ui();
                    }
                }
            }
        ));
    }

    fn load_more_matches(&self) {
        let imp = self.imp();
        let from_message_id = imp.next_from_message_id.get();
        if from_message_id == 0 || imp.is_loading_more.get() {
            return;
        }
        let Some(chat) = self.chat() else {
            return;
        };
        let query = imp.search_entry.text().trim().to_string();
        if query.is_empty() {
            return;
        }

        let gen = imp.search_generation.get();
        imp.is_loading_more.set(true);

        let chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    topic_id,
                    query,
                    None,
                    from_message_id,
                    0,
                    SEARCH_PAGE_LIMIT,
                    None,
                    client_id,
                )
                .await;

                let imp = obj.imp();
                if imp.search_generation.get() != gen {
                    return;
                }
                imp.is_loading_more.set(false);

                if let Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) = result {
                    let mut ids = imp.message_ids.borrow_mut();
                    let prev_len = ids.len();
                    for msg in found.messages {
                        if !ids.contains(&msg.id) {
                            ids.push(msg.id);
                        }
                    }
                    let new_len = ids.len();
                    drop(ids);

                    imp.next_from_message_id.set(found.next_from_message_id);
                    if new_len > prev_len {
                        let total = imp.total_count.get().max(new_len as i32);
                        imp.total_count.set(total);
                        if imp.current_index.get() + 1 < new_len {
                            imp.current_index.set(imp.current_index.get() + 1);
                            obj.update_counter_and_emit();
                            return;
                        }
                    }
                    obj.update_counter_ui();
                }
            }
        ));
    }

    fn select_older_match(&self) {
        let imp = self.imp();
        let len = imp.message_ids.borrow().len();
        if len == 0 {
            return;
        }
        let current = imp.current_index.get();
        if current + 1 < len {
            imp.current_index.set(current + 1);
            self.update_counter_and_emit();
        } else if imp.next_from_message_id.get() != 0 {
            self.load_more_matches();
        }
    }

    fn select_newer_match(&self) {
        let imp = self.imp();
        let len = imp.message_ids.borrow().len();
        if len == 0 {
            return;
        }
        let current = imp.current_index.get();
        if current > 0 {
            imp.current_index.set(current - 1);
            self.update_counter_and_emit();
        }
    }

    fn update_counter_and_emit(&self) {
        self.update_counter_ui();
        let msg_id = {
            let ids = self.imp().message_ids.borrow();
            ids.get(self.imp().current_index.get()).copied()
        };
        if let Some(message_id) = msg_id {
            self.emit_by_name::<()>("jump-to-message", &[&message_id]);
        }
    }

    fn update_counter_ui(&self) {
        let imp = self.imp();
        let len = imp.message_ids.borrow().len();
        let query_empty = imp.search_entry.text().trim().is_empty();

        if query_empty {
            imp.count_label.set_text("");
            imp.prev_button.set_sensitive(false);
            imp.next_button.set_sensitive(false);
        } else if len == 0 {
            imp.count_label.set_text("0 / 0");
            imp.prev_button.set_sensitive(false);
            imp.next_button.set_sensitive(false);
        } else {
            let current = imp.current_index.get();
            let total = imp.total_count.get().max(len as i32);
            imp.count_label
                .set_text(&format!("{} / {}", current + 1, total));
            imp.next_button.set_sensitive(current > 0);
            imp.prev_button
                .set_sensitive(current + 1 < len || imp.next_from_message_id.get() != 0);
        }
    }

    pub(crate) fn connect_jump_to_message<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("jump-to-message", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let message_id = values[1].get::<i64>().unwrap();
            f(&obj, message_id);
            None
        })
    }
}
