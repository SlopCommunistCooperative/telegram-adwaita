use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::utils;

const PINNED_PAGE_LIMIT: i32 = 50;
const MAX_INDICATOR_SEGMENTS: usize = 4;

#[derive(Clone, Debug)]
struct PinnedEntry {
    message_id: i64,
    sender: String,
    preview: String,
    date_label: String,
}

fn entry_from_td_message(chat: &model::Chat, td_msg: tdlib::types::Message) -> PinnedEntry {
    let message = model::Message::new(chat, td_msg);
    let message_id = message.id();
    let sender = strings::message_sender(&message.sender(), true);
    let preview = strings::message_content(&message).replace(['\n', '\r'], " ");
    let date_label = format_pin_date(message.date());
    PinnedEntry {
        message_id,
        sender,
        preview,
        date_label,
    }
}

fn format_pin_date(unix_secs: i32) -> String {
    let Ok(dt) = glib::DateTime::from_unix_utc(i64::from(unix_secs)).and_then(|t| t.to_local())
    else {
        return String::new();
    };
    let same_year = glib::DateTime::now_local()
        .map(|now| now.year() == dt.year())
        .unwrap_or(true);
    let fmt = if same_year { "%d %b, %H:%M" } else { "%d %b %Y" };
    dt.format(fmt).map(|s| s.to_string()).unwrap_or_default()
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct PinnedMessageBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) pinned_items: RefCell<Vec<PinnedEntry>>,
        pub(super) total_count: Cell<i32>,
        pub(super) next_from_message_id: Cell<i64>,
        pub(super) active_index: Cell<usize>,
        pub(super) load_generation: Cell<u64>,
        pub(super) permissions_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) pinned_changed_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) indicator_box: gtk::Box,
        pub(super) title_label: gtk::Label,
        pub(super) preview_label: gtk::Label,
        pub(super) list_button: gtk::Button,
        pub(super) unpin_button: gtk::Button,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PinnedMessageBar {
        const NAME: &'static str = "PaplPinnedMessageBar";
        type Type = super::PinnedMessageBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for PinnedMessageBar {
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
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "chat" => {
                    let chat = value.get::<Option<model::Chat>>().ok().flatten();
                    obj.set_chat(chat.as_ref());
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let Some(chat) = self.chat.upgrade() {
                if let Some(handler) = self.permissions_handler.take() {
                    chat.disconnect(handler);
                }
                if let Some(handler) = self.pinned_changed_handler.take() {
                    chat.disconnect(handler);
                }
            }
        }
    }

    impl WidgetImpl for PinnedMessageBar {}
    impl BinImpl for PinnedMessageBar {}
}

glib::wrapper! {
    pub(crate) struct PinnedMessageBar(ObjectSubclass<imp::PinnedMessageBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for PinnedMessageBar {
    fn default() -> Self {
        Self::new()
    }
}

impl PinnedMessageBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        self.set_visible(false);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();

        let jump_button = gtk::Button::builder()
            .hexpand(true)
            .focus_on_click(false)
            .css_classes(["flat", "pinned-bar-button"])
            .build();

        let content_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .build();

        imp.indicator_box
            .set_orientation(gtk::Orientation::Vertical);
        imp.indicator_box.set_spacing(2);
        imp.indicator_box.set_valign(gtk::Align::Fill);
        imp.indicator_box.set_margin_top(2);
        imp.indicator_box.set_margin_bottom(2);

        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(1)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        imp.title_label.set_xalign(0.0);
        imp.title_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.title_label.set_single_line_mode(true);
        imp.title_label.add_css_class("caption-heading");
        imp.title_label.add_css_class("accent");

        imp.preview_label.set_xalign(0.0);
        imp.preview_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.preview_label.set_single_line_mode(true);
        imp.preview_label.add_css_class("caption");
        imp.preview_label.add_css_class("dim-label");

        text_box.append(&imp.title_label);
        text_box.append(&imp.preview_label);

        content_box.append(&imp.indicator_box);
        content_box.append(&text_box);
        jump_button.set_child(Some(&content_box));

        jump_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_bar_clicked();
            }
        ));

        imp.list_button.set_icon_name("view-list-symbolic");
        imp.list_button.set_valign(gtk::Align::Center);
        imp.list_button.set_focus_on_click(false);
        imp.list_button
            .set_tooltip_text(Some(&gettext("All Pinned Messages")));
        imp.list_button.add_css_class("flat");
        imp.list_button.add_css_class("circular");
        imp.list_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.open_pinned_list_dialog();
            }
        ));

        imp.unpin_button.set_icon_name("window-close-symbolic");
        imp.unpin_button.set_valign(gtk::Align::Center);
        imp.unpin_button.set_focus_on_click(false);
        imp.unpin_button
            .set_tooltip_text(Some(&gettext("Unpin message")));
        imp.unpin_button.add_css_class("flat");
        imp.unpin_button.add_css_class("circular");
        imp.unpin_button.set_visible(false);
        imp.unpin_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.unpin_current_message();
            }
        ));

        row.append(&jump_button);
        row.append(&imp.list_button);
        row.append(&imp.unpin_button);

        outer.append(&row);
        outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        self.set_child(Some(&outer));
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if old_chat.as_ref() == chat {
            return;
        }

        let imp = self.imp();
        if let Some(old_chat) = old_chat {
            if let Some(handler) = imp.permissions_handler.take() {
                old_chat.disconnect(handler);
            }
            if let Some(handler) = imp.pinned_changed_handler.take() {
                old_chat.disconnect(handler);
            }
        }

        imp.chat.set(chat);
        imp.topic_id.replace(None);
        imp.pinned_items.borrow_mut().clear();
        imp.total_count.set(0);
        imp.next_from_message_id.set(0);
        imp.active_index.set(0);
        self.set_visible(false);

        if let Some(chat) = chat {
            let perm_handler = chat.connect_permissions_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat| {
                    obj.imp().unpin_button.set_visible(can_unpin_chat(chat));
                }
            ));
            imp.permissions_handler.replace(Some(perm_handler));

            let pin_handler = chat.connect_pinned_messages_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.refresh();
                }
            ));
            imp.pinned_changed_handler.replace(Some(pin_handler));

            imp.unpin_button.set_visible(can_unpin_chat(chat));
            self.refresh();
        } else {
            imp.load_generation
                .set(imp.load_generation.get().wrapping_add(1));
        }

        self.notify("chat");
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        if *self.imp().topic_id.borrow() == topic_id {
            return;
        }
        self.imp().topic_id.replace(topic_id);
        self.refresh();
    }

    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let Some(chat) = self.chat() else {
            imp.pinned_items.borrow_mut().clear();
            imp.total_count.set(0);
            imp.next_from_message_id.set(0);
            self.set_visible(false);
            return;
        };

        let chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let result = chat
                    .search_messages(
                        topic_id,
                        String::new(),
                        0,
                        0,
                        PINNED_PAGE_LIMIT,
                        Some(tdlib::enums::SearchMessagesFilter::Pinned),
                    )
                    .await;

                let imp = obj.imp();
                if imp.load_generation.get() != gen {
                    return;
                }

                match result {
                    Ok(found) => {
                        let entries: Vec<PinnedEntry> = found
                            .messages
                            .into_iter()
                            .map(|m| entry_from_td_message(&chat, m))
                            .collect();
                        let total = found.total_count.max(entries.len() as i32);
                        imp.total_count.set(total);
                        imp.next_from_message_id.set(found.next_from_message_id);
                        imp.pinned_items.replace(entries);
                        imp.active_index.set(0);
                        obj.render_active_entry(&chat);
                    }
                    Err(e) => {
                        log::debug!("Failed to fetch pinned messages for chat {chat_id}: {e:?}");
                        imp.pinned_items.borrow_mut().clear();
                        imp.total_count.set(0);
                        imp.next_from_message_id.set(0);
                        obj.set_visible(false);
                    }
                }
            }
        ));
    }

    fn render_active_entry(&self, chat: &model::Chat) {
        let imp = self.imp();
        let items = imp.pinned_items.borrow();
        if items.is_empty() {
            self.set_visible(false);
            return;
        }

        let idx = imp.active_index.get().min(items.len() - 1);
        imp.active_index.set(idx);
        let entry = &items[idx];
        let total = imp.total_count.get().max(items.len() as i32) as usize;

        let title = if total > 1 {
            gettext_f(
                "Pinned Message · {index}/{total} · {sender}",
                &[
                    ("index", &(idx + 1).to_string()),
                    ("total", &total.to_string()),
                    ("sender", &entry.sender),
                ],
            )
        } else {
            gettext_f("Pinned · {sender}", &[("sender", &entry.sender)])
        };

        imp.title_label.set_text(&title);
        imp.preview_label.set_text(&entry.preview);
        imp.list_button.set_tooltip_text(Some(&ngettext_f(
            "All Pinned Messages ({count})",
            "All Pinned Messages ({count})",
            total as u32,
            &[("count", &total.to_string())],
        )));
        imp.unpin_button.set_visible(can_unpin_chat(chat));

        self.rebuild_indicator_segments(total, idx);
        self.set_visible(true);
    }

    fn rebuild_indicator_segments(&self, total: usize, active_idx: usize) {
        let box_ = &self.imp().indicator_box;
        while let Some(child) = box_.first_child() {
            box_.remove(&child);
        }

        let seg_count = total.clamp(1, MAX_INDICATOR_SEGMENTS);
        let active_seg = if total <= MAX_INDICATOR_SEGMENTS {
            active_idx.min(seg_count - 1)
        } else {
            (active_idx * seg_count) / total.max(1)
        };

        for seg in 0..seg_count {
            let pill = gtk::Box::builder()
                .vexpand(true)
                .width_request(3)
                .build();
            pill.add_css_class("pinned-indicator-segment");
            if seg == active_seg {
                pill.add_css_class("active");
            }
            box_.append(&pill);
        }
    }

    fn on_bar_clicked(&self) {
        let imp = self.imp();
        let (message_id, next_index) = {
            let items = imp.pinned_items.borrow();
            if items.is_empty() {
                return;
            }
            let idx = imp.active_index.get().min(items.len() - 1);
            let msg_id = items[idx].message_id;
            let next = (idx + 1) % items.len();
            (msg_id, next)
        };

        self.emit_by_name::<()>("jump-to-message", &[&message_id]);

        if imp.pinned_items.borrow().len() > 1 {
            imp.active_index.set(next_index);
            if let Some(chat) = self.chat() {
                self.render_active_entry(&chat);
            }
        }
    }

    fn open_pinned_list_dialog(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let items = self.imp().pinned_items.borrow().clone();
        if items.is_empty() {
            return;
        }
        let total = self.imp().total_count.get().max(items.len() as i32);
        let can_unpin = can_unpin_chat(&chat);

        let dialog = adw::Dialog::builder()
            .title(gettext("Pinned Messages"))
            .content_width(440)
            .content_height(520)
            .build();

        let header = adw::HeaderBar::new();
        let title_widget = adw::WindowTitle::new(
            &gettext("Pinned Messages"),
            &ngettext_f(
                "{count} message",
                "{count} messages",
                total as u32,
                &[("count", &total.to_string())],
            ),
        );
        header.set_title_widget(Some(&title_widget));

        if can_unpin && total > 1 {
            let unpin_all_btn = gtk::Button::builder()
                .label(gettext("Unpin All"))
                .focus_on_click(false)
                .css_classes(["flat", "destructive-action"])
                .build();
            unpin_all_btn.connect_clicked(clone!(
                #[weak(rename_to = bar)]
                self,
                #[weak]
                dialog,
                move |_| {
                    bar.confirm_unpin_all(&dialog);
                }
            ));
            header.pack_end(&unpin_all_btn);
        }

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .css_classes(["boxed-list"])
            .build();
        list_box.connect_row_activated(clone!(
            #[weak(rename_to = bar)]
            self,
            #[weak]
            dialog,
            move |_, row| {
                if let Ok(msg_id) = row.widget_name().as_str().parse::<i64>() {
                    dialog.close();
                    bar.jump_to_pinned_id(msg_id);
                }
            }
        ));

        for entry in &items {
            list_box.append(&self.build_pinned_list_row(entry, can_unpin, &dialog));
        }

        let inner_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(16)
            .margin_start(12)
            .margin_end(12)
            .build();
        inner_box.append(&list_box);

        let next_from = self.imp().next_from_message_id.get();
        if next_from != 0 && (items.len() as i32) < total {
            let load_more_btn = gtk::Button::builder()
                .label(gettext("Load More"))
                .halign(gtk::Align::Center)
                .focus_on_click(false)
                .css_classes(["pill"])
                .build();
            load_more_btn.connect_clicked(clone!(
                #[weak(rename_to = bar)]
                self,
                #[weak]
                list_box,
                #[weak]
                dialog,
                move |btn| {
                    bar.load_more_into_dialog(btn, &list_box, &dialog, can_unpin);
                }
            ));
            inner_box.append(&load_more_btn);
        }

        let clamp = adw::Clamp::builder()
            .maximum_size(460)
            .child(&inner_box)
            .build();

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.set_content(Some(&scrolled));
        dialog.set_child(Some(&toolbar_view));

        dialog.present(Some(self));
    }

    fn build_pinned_list_row(
        &self,
        entry: &PinnedEntry,
        can_unpin: bool,
        dialog: &adw::Dialog,
    ) -> gtk::ListBoxRow {
        let row_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(10)
            .margin_end(8)
            .build();

        let pin_icon = gtk::Image::builder()
            .icon_name("view-pin-symbolic")
            .pixel_size(16)
            .valign(gtk::Align::Start)
            .margin_top(2)
            .css_classes(["accent"])
            .build();

        let text_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();

        let top_line = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .build();

        let sender_lbl = gtk::Label::builder()
            .label(&entry.sender)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .css_classes(["heading"])
            .build();

        let date_lbl = gtk::Label::builder()
            .label(&entry.date_label)
            .xalign(1.0)
            .single_line_mode(true)
            .css_classes(["caption", "dim-label", "numeric"])
            .build();

        top_line.append(&sender_lbl);
        top_line.append(&date_lbl);

        let preview_lbl = gtk::Label::builder()
            .label(&entry.preview)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["body"])
            .build();

        text_col.append(&top_line);
        text_col.append(&preview_lbl);

        row_box.append(&pin_icon);
        row_box.append(&text_col);

        let list_row = gtk::ListBoxRow::builder()
            .name(entry.message_id.to_string())
            .activatable(true)
            .selectable(false)
            .child(&row_box)
            .build();

        let msg_id = entry.message_id;
        if can_unpin {
            let unpin_btn = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(gettext("Unpin message"))
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .css_classes(["flat", "circular"])
                .build();
            unpin_btn.connect_clicked(clone!(
                #[weak(rename_to = bar)]
                self,
                #[weak]
                list_row,
                #[weak]
                dialog,
                move |btn| {
                    btn.set_sensitive(false);
                    bar.unpin_specific_message(msg_id, Some((list_row, dialog)));
                }
            ));
            row_box.append(&unpin_btn);
        }

        list_row
    }

    fn jump_to_pinned_id(&self, message_id: i64) {
        let imp = self.imp();
        if let Some(pos) = imp
            .pinned_items
            .borrow()
            .iter()
            .position(|e| e.message_id == message_id)
        {
            imp.active_index.set(pos);
            if let Some(chat) = self.chat() {
                self.render_active_entry(&chat);
            }
        }
        self.emit_by_name::<()>("jump-to-message", &[&message_id]);
    }

    fn load_more_into_dialog(
        &self,
        btn: &gtk::Button,
        list_box: &gtk::ListBox,
        dialog: &adw::Dialog,
        can_unpin: bool,
    ) {
        let Some(chat) = self.chat() else {
            return;
        };
        let from_id = self.imp().next_from_message_id.get();
        if from_id == 0 {
            btn.set_visible(false);
            return;
        }
        let topic_id = self.imp().topic_id.borrow().clone();
        let gen = self.imp().load_generation.get();
        btn.set_sensitive(false);

        utils::spawn(clone!(
            #[weak(rename_to = bar)]
            self,
            #[weak]
            chat,
            #[weak]
            btn,
            #[weak]
            list_box,
            #[weak]
            dialog,
            async move {
                let res = chat
                    .search_messages(
                        topic_id,
                        String::new(),
                        from_id,
                        0,
                        PINNED_PAGE_LIMIT,
                        Some(tdlib::enums::SearchMessagesFilter::Pinned),
                    )
                    .await;
                btn.set_sensitive(true);
                if bar.imp().load_generation.get() != gen {
                    return;
                }
                if let Ok(found) = res {
                    let new_entries: Vec<PinnedEntry> = found
                        .messages
                        .into_iter()
                        .map(|m| entry_from_td_message(&chat, m))
                        .collect();
                    let next = found.next_from_message_id;
                    bar.imp().next_from_message_id.set(next);
                    for entry in &new_entries {
                        list_box.append(&bar.build_pinned_list_row(entry, can_unpin, &dialog));
                    }
                    bar.imp().pinned_items.borrow_mut().extend(new_entries);
                    let total = bar.imp().total_count.get();
                    if next == 0 || (bar.imp().pinned_items.borrow().len() as i32) >= total {
                        btn.set_visible(false);
                    }
                }
            }
        ));
    }

    fn unpin_current_message(&self) {
        let imp = self.imp();
        let msg_id = {
            let items = imp.pinned_items.borrow();
            let idx = imp.active_index.get();
            items.get(idx).or_else(|| items.first()).map(|e| e.message_id)
        };
        let Some(message_id) = msg_id else {
            return;
        };
        imp.unpin_button.set_sensitive(false);
        self.unpin_specific_message(message_id, None);
    }

    fn unpin_specific_message(
        &self,
        message_id: i64,
        dialog_row: Option<(gtk::ListBoxRow, adw::Dialog)>,
    ) {
        let Some(chat) = self.chat() else {
            return;
        };
        if !can_unpin_chat(&chat) {
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let res = chat.unpin_message(message_id).await;
                obj.imp().unpin_button.set_sensitive(true);
                match res {
                    Ok(_) => {
                        if let Some((row, dialog)) = dialog_row {
                            if let Some(parent) = row.parent().and_downcast::<gtk::ListBox>() {
                                parent.remove(&row);
                                if parent.first_child().is_none() {
                                    dialog.close();
                                }
                            }
                        }
                        obj.refresh();
                    }
                    Err(e) => {
                        log::warn!("Failed to unpin message {message_id}: {e:?}");
                    }
                }
            }
        ));
    }

    fn confirm_unpin_all(&self, parent_dialog: &adw::Dialog) {
        let Some(chat) = self.chat() else {
            return;
        };
        let alert = adw::AlertDialog::new(
            Some(&gettext("Unpin all messages?")),
            Some(&gettext(
                "All pinned messages in this chat will be unpinned.",
            )),
        );
        alert.add_responses(&[("cancel", &gettext("Cancel")), ("unpin", &gettext("Unpin All"))]);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");
        alert.set_response_appearance("unpin", adw::ResponseAppearance::Destructive);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            #[weak]
            parent_dialog,
            async move {
                if alert.choose_future(Some(&parent_dialog)).await == "unpin" {
                    match chat.unpin_all_messages().await {
                        Ok(_) => {
                            parent_dialog.close();
                            obj.refresh();
                        }
                        Err(e) => {
                            log::warn!("Failed to unpin all messages: {e:?}");
                        }
                    }
                }
            }
        ));
    }

    pub(crate) fn connect_jump_to_message<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("jump-to-message", true, move |values| {
            let obj = values.first().and_then(|v| v.get::<Self>().ok())?;
            let message_id = values.get(1).and_then(|v| v.get::<i64>().ok())?;
            f(&obj, message_id);
            None
        })
    }
}

fn can_unpin_chat(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;

    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => true,
        model::ChatType::BasicGroup(group) => match group.status().0 {
            Creator(_) => true,
            Administrator(admin) => admin.rights.can_pin_messages,
            Member(_) => chat.permissions().0.can_pin_messages,
            Restricted(r) => r.permissions.can_pin_messages && chat.permissions().0.can_pin_messages,
            Left | Banned(_) => false,
        },
        model::ChatType::Supergroup(sg) => match sg.status().0 {
            Creator(_) => true,
            Administrator(admin) => {
                if sg.is_channel() {
                    admin.rights.can_edit_messages
                } else {
                    admin.rights.can_pin_messages
                }
            }
            Member(_) => !sg.is_channel() && chat.permissions().0.can_pin_messages,
            Restricted(r) => {
                !sg.is_channel()
                    && r.permissions.can_pin_messages
                    && chat.permissions().0.can_pin_messages
            }
            Left | Banned(_) => false,
        },
    }
}
