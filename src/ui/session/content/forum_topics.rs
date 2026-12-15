use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;

use crate::model;
use crate::utils;

const TOPIC_FETCH_LIMIT: i32 = 100;

/// Converts an optional `forum_topic_id` into a TDLib `MessageTopic::Forum`.
pub(crate) fn message_topic_from_id(topic_id: Option<i32>) -> Option<tdlib::enums::MessageTopic> {
    topic_id
        .filter(|&id| id > 0)
        .map(|forum_topic_id| {
            tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum { forum_topic_id })
        })
}

mod bar_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicsBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selected_topic_id: Cell<i32>,
        pub(super) load_generation: Cell<u64>,
        pub(super) topics: RefCell<Vec<tdlib::types::ForumTopic>>,
        pub(super) vertical: Cell<bool>,
        pub(super) outer_box: OnceCell<gtk::Box>,
        pub(super) bar_row: OnceCell<gtk::Box>,
        pub(super) scrolled: OnceCell<gtk::ScrolledWindow>,
        pub(super) separator: OnceCell<gtk::Separator>,
        pub(super) dock_button: OnceCell<gtk::Button>,
        pub(super) pills_box: gtk::Box,
        pub(super) buttons: RefCell<Vec<(i32, gtk::ToggleButton)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicsBar {
        const NAME: &'static str = "PaplForumTopicsBar";
        type Type = super::ForumTopicsBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ForumTopicsBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("topic-selected")
                        .param_types([i32::static_type()])
                        .build(),
                    Signal::builder("dock-toggled").build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecInt::builder("selected-topic-id")
                        .minimum(0)
                        .default_value(0)
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.set_chat(value.get::<Option<model::Chat>>().unwrap().as_ref()),
                "selected-topic-id" => {
                    let raw: i32 = value.get().unwrap();
                    obj.set_selected_topic_id(if raw > 0 { Some(raw) } else { None });
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "selected-topic-id" => obj.imp().selected_topic_id.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }
    }

    impl WidgetImpl for ForumTopicsBar {}
    impl BinImpl for ForumTopicsBar {}
}

glib::wrapper! {
    pub(crate) struct ForumTopicsBar(ObjectSubclass<bar_imp::ForumTopicsBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopicsBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ForumTopicsBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();
        self.set_visible(false);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let bar_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();

        imp.pills_box.set_orientation(gtk::Orientation::Horizontal);
        imp.pills_box.set_spacing(6);

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .child(&imp.pills_box)
            .build();

        let all_topics_button = gtk::Button::builder()
            .icon_name("view-list-symbolic")
            .tooltip_text(gettext("All Forum Topics"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        all_topics_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.open_topics_dialog();
            }
        ));

        let dock_button = gtk::Button::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(gettext("Dock Topics on the Left"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        dock_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.toggle_dock();
            }
        ));

        let controls_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .valign(gtk::Align::Center)
            .build();
        controls_box.append(&dock_button);
        controls_box.append(&all_topics_button);

        bar_row.append(&scrolled);
        bar_row.append(&controls_box);

        let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
        outer.append(&bar_row);
        outer.append(&separator);

        let _ = imp.outer_box.set(outer.clone());
        let _ = imp.bar_row.set(bar_row);
        let _ = imp.scrolled.set(scrolled);
        let _ = imp.separator.set(separator);
        let _ = imp.dock_button.set(dock_button);

        self.set_child(Some(&outer));
    }

    pub(crate) fn is_vertical(&self) -> bool {
        self.imp().vertical.get()
    }

    pub(crate) fn toggle_dock(&self) {
        let imp = self.imp();
        let vertical = !imp.vertical.get();
        imp.vertical.set(vertical);

        if let Some(outer) = imp.outer_box.get() {
            outer.set_orientation(if vertical {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
        }
        if let Some(bar_row) = imp.bar_row.get() {
            bar_row.set_orientation(if vertical {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            bar_row.set_width_request(if vertical { 210 } else { -1 });
        }
        imp.pills_box.set_orientation(if vertical {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        if let Some(scrolled) = imp.scrolled.get() {
            if vertical {
                scrolled.set_hscrollbar_policy(gtk::PolicyType::Never);
                scrolled.set_vscrollbar_policy(gtk::PolicyType::Automatic);
                scrolled.set_vexpand(true);
            } else {
                scrolled.set_hscrollbar_policy(gtk::PolicyType::Automatic);
                scrolled.set_vscrollbar_policy(gtk::PolicyType::Never);
                scrolled.set_vexpand(false);
            }
        }
        if let Some(sep) = imp.separator.get() {
            sep.set_orientation(if vertical {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
        }
        if let Some(btn) = imp.dock_button.get() {
            btn.set_tooltip_text(Some(&if vertical {
                gettext("Dock Topics at the Top")
            } else {
                gettext("Dock Topics on the Left")
            }));
        }

        self.emit_by_name::<()>("dock-toggled", &[]);
    }

    pub(crate) fn connect_dock_toggled<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("dock-toggled", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        let imp = self.imp();
        imp.chat.set(chat);
        imp.selected_topic_id.set(0);
        imp.topics.borrow_mut().clear();
        self.clear_pills();
        self.set_visible(false);

        if chat.is_some() {
            self.refresh();
        } else {
            imp.load_generation
                .set(imp.load_generation.get().wrapping_add(1));
        }

        self.notify("chat");
        self.notify("selected-topic-id");
    }

    pub(crate) fn selected_topic_id(&self) -> Option<i32> {
        let id = self.imp().selected_topic_id.get();
        (id > 0).then_some(id)
    }

    #[allow(dead_code)]
    pub(crate) fn selected_message_topic(&self) -> Option<tdlib::enums::MessageTopic> {
        message_topic_from_id(self.selected_topic_id())
    }

    pub(crate) fn set_selected_topic_id(&self, topic_id: Option<i32>) {
        let raw = topic_id.filter(|&id| id > 0).unwrap_or(0);
        self.sync_active_button(raw);
        if self.imp().selected_topic_id.get() == raw {
            return;
        }

        self.imp().selected_topic_id.set(raw);
        self.notify("selected-topic-id");
        self.emit_by_name::<()>("topic-selected", &[&raw]);
    }

    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let Some(chat) = self.chat() else {
            self.set_visible(false);
            return;
        };

        let Some(supergroup) = chat.chat_type().supergroup().cloned() else {
            self.set_visible(false);
            return;
        };
        if supergroup.is_channel() {
            self.set_visible(false);
            return;
        }

        let chat_id = chat.id();
        let sg_id = supergroup.id();
        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let sg_result = tdlib::functions::get_supergroup(sg_id, client_id).await;
                if obj.imp().load_generation.get() != gen {
                    return;
                }

                let is_forum = matches!(
                    sg_result,
                    Ok(tdlib::enums::Supergroup::Supergroup(sg)) if sg.is_forum
                );
                if !is_forum {
                    obj.set_visible(false);
                    return;
                }

                let topics_result = tdlib::functions::get_forum_topics(
                    chat_id,
                    String::new(),
                    0,
                    0,
                    0,
                    TOPIC_FETCH_LIMIT,
                    client_id,
                )
                .await;

                if obj.imp().load_generation.get() != gen {
                    return;
                }

                match topics_result {
                    Ok(tdlib::enums::ForumTopics::ForumTopics(data)) => {
                        *obj.imp().topics.borrow_mut() = data.topics;
                        obj.rebuild_pills();
                        obj.set_visible(true);
                    }
                    Err(e) => {
                        log::debug!("Failed to load forum topics for chat {chat_id}: {e:?}");
                        obj.set_visible(false);
                    }
                }
            }
        ));
    }

    pub(crate) fn open_topics_dialog(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let dialog = ForumTopicsDialog::new(&chat, self.selected_topic_id());
        dialog.connect_topic_selected(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, topic_id| {
                obj.set_selected_topic_id(topic_id);
            }
        ));
        dialog.present(Some(self));
    }

    fn clear_pills(&self) {
        let imp = self.imp();
        imp.buttons.borrow_mut().clear();
        while let Some(child) = imp.pills_box.first_child() {
            imp.pills_box.remove(&child);
        }
    }

    fn rebuild_pills(&self) {
        self.clear_pills();
        let imp = self.imp();
        let selected = imp.selected_topic_id.get();

        // "All" pill
        let all_btn = gtk::ToggleButton::builder()
            .active(selected == 0)
            .css_classes(["flat", "pill"])
            .build();
        let all_label = gtk::Label::new(Some(&gettext("All")));
        all_label.add_css_class("caption-heading");
        all_btn.set_child(Some(&all_label));
        all_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.set_selected_topic_id(None);
            }
        ));
        imp.pills_box.append(&all_btn);
        imp.buttons.borrow_mut().push((0, all_btn));

        let topics = imp.topics.borrow().clone();
        for topic in topics {
            let topic_id = topic.info.forum_topic_id;
            let btn = gtk::ToggleButton::builder()
                .active(selected == topic_id)
                .css_classes(["flat", "pill"])
                .build();

            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .build();

            let badge = create_topic_icon_badge(
                topic.info.icon.color,
                topic.info.is_general,
                topic.info.is_closed,
                16,
            );
            let name_label = gtk::Label::builder()
                .label(&topic.info.name)
                .single_line_mode(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(20)
                .css_classes(["caption"])
                .build();

            row.append(&badge);
            row.append(&name_label);

            if topic.unread_count > 0 {
                let unread = gtk::Label::builder()
                    .label(topic.unread_count.to_string())
                    .css_classes(["unread-count"])
                    .build();
                row.append(&unread);
            }

            btn.set_child(Some(&row));
            btn.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.set_selected_topic_id(Some(topic_id));
                }
            ));

            imp.pills_box.append(&btn);
            imp.buttons.borrow_mut().push((topic_id, btn));
        }
    }

    fn sync_active_button(&self, active_id: i32) {
        let buttons = self.imp().buttons.borrow();
        for (id, btn) in buttons.iter() {
            let should_be_active = *id == active_id;
            if btn.is_active() != should_be_active {
                btn.set_active(should_be_active);
            }
        }
    }

    pub(crate) fn connect_topic_selected<F: Fn(&Self, Option<i32>) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-selected", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let raw = values[1].get::<i32>().unwrap();
            f(&obj, (raw > 0).then_some(raw));
            None
        })
    }
}

mod dialog_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicsDialog {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selected_topic_id: Cell<i32>,
        pub(super) load_generation: Cell<u64>,
        pub(super) search_entry: OnceCell<gtk::SearchEntry>,
        pub(super) list_box: OnceCell<gtk::ListBox>,
        pub(super) stack: OnceCell<gtk::Stack>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicsDialog {
        const NAME: &'static str = "PaplForumTopicsDialog";
        type Type = super::ForumTopicsDialog;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for ForumTopicsDialog {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("topic-selected")
                    .param_types([i32::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }
    }

    impl WidgetImpl for ForumTopicsDialog {}
    impl AdwDialogImpl for ForumTopicsDialog {}
}

glib::wrapper! {
    pub(crate) struct ForumTopicsDialog(ObjectSubclass<dialog_imp::ForumTopicsDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ForumTopicsDialog {
    pub(crate) fn new(chat: &model::Chat, selected_topic_id: Option<i32>) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.chat.set(Some(chat));
        imp.selected_topic_id
            .set(selected_topic_id.filter(|&id| id > 0).unwrap_or(0));
        obj.load_topics(String::new());
        obj
    }

    fn build_ui(&self) {
        let imp = self.imp();

        self.set_title(&gettext("Forum Topics"));
        self.set_content_width(400);
        self.set_content_height(520);

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&adw::HeaderBar::new());

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search topics…"))
            .hexpand(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        toolbar_view.add_top_bar(&search_entry);

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |entry| {
                obj.load_topics(entry.text().trim().to_string());
            }
        ));

        let stack = gtk::Stack::new();

        let spinner = adw::Spinner::new();
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        stack.add_named(&spinner, Some("loading"));

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["navigation-sidebar"])
            .build();

        list_box.connect_row_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, row| {
                let name = row.widget_name();
                if let Ok(topic_id) = name.as_str().parse::<i32>() {
                    obj.emit_by_name::<()>("topic-selected", &[&topic_id]);
                    obj.close();
                }
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list_box)
            .build();
        stack.add_named(&scrolled, Some("list"));

        let empty = adw::StatusPage::builder()
            .icon_name("system-search-symbolic")
            .title(gettext("No Topics Found"))
            .build();
        stack.add_named(&empty, Some("empty"));

        toolbar_view.set_content(Some(&stack));
        self.set_child(Some(&toolbar_view));

        imp.search_entry.set(search_entry).unwrap();
        imp.list_box.set(list_box).unwrap();
        imp.stack.set(stack).unwrap();
    }

    fn load_topics(&self, query: String) {
        let Some(chat) = self.imp().chat.upgrade() else {
            return;
        };

        let imp = self.imp();
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        if let Some(stack) = imp.stack.get() {
            stack.set_visible_child_name("loading");
        }

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_forum_topics(
                    chat_id,
                    query.clone(),
                    0,
                    0,
                    0,
                    TOPIC_FETCH_LIMIT,
                    client_id,
                )
                .await;

                let imp = obj.imp();
                if imp.load_generation.get() != gen {
                    return;
                }

                let Some(list_box) = imp.list_box.get() else {
                    return;
                };
                while let Some(child) = list_box.first_child() {
                    list_box.remove(&child);
                }

                match result {
                    Ok(tdlib::enums::ForumTopics::ForumTopics(data)) => {
                        if query.is_empty() {
                            list_box.append(&obj.build_all_topics_row());
                        }

                        if data.topics.is_empty() && !query.is_empty() {
                            if let Some(stack) = imp.stack.get() {
                                stack.set_visible_child_name("empty");
                            }
                            return;
                        }

                        for topic in data.topics {
                            list_box.append(&obj.build_topic_row(&topic));
                        }

                        if let Some(stack) = imp.stack.get() {
                            stack.set_visible_child_name("list");
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to fetch forum topics: {e:?}");
                        if let Some(stack) = imp.stack.get() {
                            stack.set_visible_child_name("empty");
                        }
                    }
                }
            }
        ));
    }

    fn build_all_topics_row(&self) -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::new();
        row.set_widget_name("0");

        let box_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(10)
            .build();

        let icon = gtk::Image::builder()
            .icon_name("view-grid-symbolic")
            .pixel_size(20)
            .build();

        let label = gtk::Label::builder()
            .label(gettext("All Messages"))
            .xalign(0.0)
            .hexpand(true)
            .build();
        label.add_css_class("heading");

        box_row.append(&icon);
        box_row.append(&label);

        if self.imp().selected_topic_id.get() == 0 {
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            box_row.append(&check);
        }

        row.set_child(Some(&box_row));
        row
    }

    fn build_topic_row(&self, topic: &tdlib::types::ForumTopic) -> gtk::ListBoxRow {
        let topic_id = topic.info.forum_topic_id;
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(&topic_id.to_string());

        let box_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(10)
            .build();

        let badge = create_topic_icon_badge(
            topic.info.icon.color,
            topic.info.is_general,
            topic.info.is_closed,
            24,
        );

        let name_label = gtk::Label::builder()
            .label(&topic.info.name)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .build();

        box_row.append(&badge);
        box_row.append(&name_label);

        if topic.is_pinned {
            let pin = gtk::Image::builder()
                .icon_name("view-pin-symbolic")
                .css_classes(["dim-label"])
                .build();
            box_row.append(&pin);
        }

        if topic.info.is_closed {
            let lock = gtk::Image::builder()
                .icon_name("changes-prevent-symbolic")
                .css_classes(["dim-label"])
                .build();
            box_row.append(&lock);
        }

        if topic.unread_count > 0 {
            let unread = gtk::Label::builder()
                .label(topic.unread_count.to_string())
                .css_classes(["unread-count"])
                .build();
            box_row.append(&unread);
        }

        if self.imp().selected_topic_id.get() == topic_id {
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            box_row.append(&check);
        }

        row.set_child(Some(&box_row));
        row
    }

    pub(crate) fn connect_topic_selected<F: Fn(&Self, Option<i32>) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-selected", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let raw = values[1].get::<i32>().unwrap();
            f(&obj, (raw > 0).then_some(raw));
            None
        })
    }
}

fn create_topic_icon_badge(
    rgb_color: i32,
    is_general: bool,
    is_closed: bool,
    size: i32,
) -> gtk::Widget {
    let overlay = gtk::Overlay::new();
    overlay.set_valign(gtk::Align::Center);
    overlay.set_halign(gtk::Align::Center);

    let r = (((rgb_color >> 16) & 0xFF) as f64) / 255.0;
    let g = (((rgb_color >> 8) & 0xFF) as f64) / 255.0;
    let b = ((rgb_color & 0xFF) as f64) / 255.0;
    let (r, g, b) = if rgb_color == 0 {
        (0.43, 0.72, 0.94)
    } else {
        (r, g, b)
    };

    let area = gtk::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_draw_func(move |_, cr, width, height| {
        let cx = f64::from(width) / 2.0;
        let cy = f64::from(height) / 2.0;
        let radius = (f64::from(width.min(height)) / 2.0).max(1.0);
        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        cr.set_source_rgb(r, g, b);
        let _ = cr.fill();
    });

    overlay.set_child(Some(&area));

    let glyph = if is_closed {
        "×"
    } else if is_general {
        "#"
    } else {
        "•"
    };
    let glyph_label = gtk::Label::new(Some(glyph));
    glyph_label.add_css_class("caption-heading");
    glyph_label.set_halign(gtk::Align::Center);
    glyph_label.set_valign(gtk::Align::Center);
    overlay.add_overlay(&glyph_label);

    overlay.upcast()
}
