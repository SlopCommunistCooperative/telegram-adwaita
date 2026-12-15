use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

#[derive(Debug)]
struct ChecklistTaskRow {
    check_button: gtk::CheckButton,
    label: gtk::Label,
    task_id: Cell<i32>,
    updating: Cell<bool>,
}

mod checklist_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageChecklist {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) content_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) title_label: RefCell<Option<gtk::Label>>,
        pub(super) tasks_box: RefCell<Option<gtk::Box>>,
        pub(super) task_pool: RefCell<Vec<ChecklistTaskRow>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageChecklist {
        const NAME: &'static str = "PaplMessageChecklist";
        type Type = super::MessageChecklist;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagechecklist");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for MessageChecklist {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self.obj().set_message(&value.get::<model::Message>().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(old), Some(handler_id)) =
                (self.message.upgrade(), self.content_handler.take())
            {
                old.disconnect(handler_id);
            }
            self.task_pool.borrow_mut().clear();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageChecklist {}
    impl ui::MessageBaseImpl for MessageChecklist {}
}

glib::wrapper! {
    pub(crate) struct MessageChecklist(ObjectSubclass<checklist_imp::MessageChecklist>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageChecklist {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.content_handler.take()) {
            old.disconnect(handler_id);
        }

        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.update_from_message(message, false);
        }

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |msg| {
                obj.update_checklist(msg);
            }
        ));
        imp.content_handler.replace(Some(handler_id));

        self.update_checklist(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageChecklist {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) =
            (imp.message.upgrade(), imp.content_handler.take())
        {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble: ui::MessageBubble = glib::Object::new();
        bubble.add_css_class("checklist");
        bubble.add_message_label_class("caption");
        bubble.add_message_label_class("dim-label");
        bubble.set_parent(self);

        let content_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .width_request(220)
            .build();

        let title_label = gtk::Label::builder()
            .use_markup(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        title_label.add_css_class("heading");

        let tasks_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();

        content_box.append(&title_label);
        content_box.append(&tasks_box);

        bubble.set_prefix(Some(content_box.upcast_ref()));

        imp.bubble.replace(Some(bubble));
        imp.title_label.replace(Some(title_label));
        imp.tasks_box.replace(Some(tasks_box));
    }

    fn update_checklist(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageChecklist(data) = message.content().0 else {
            return;
        };
        let list = data.list;
        let imp = self.imp();

        let (title_markup, task_markups) = message.checklist_markups().unwrap_or_default();

        if let Some(title_label) = imp.title_label.borrow().clone() {
            if title_markup.is_empty() {
                title_label.set_visible(false);
            } else {
                title_label.set_markup(&title_markup);
                title_label.set_visible(true);
            }
        }

        let can_mark = list.can_mark_tasks_as_done
            || list.others_can_mark_tasks_as_done
            || message.is_outgoing();

        let total_tasks = list.tasks.len();
        let done_tasks = list
            .tasks
            .iter()
            .filter(|t| t.completion_date > 0 || t.completed_by.is_some())
            .count();

        self.ensure_task_pool(total_tasks);

        let pool_len = imp.task_pool.borrow().len();
        for idx in 0..pool_len {
            let pool = imp.task_pool.borrow();
            let row = &pool[idx];
            let check_button = row.check_button.clone();
            let label = row.label.clone();

            if let Some(task) = list.tasks.get(idx) {
                row.task_id.set(task.id);
                row.updating.set(true);
                let is_done = task.completion_date > 0 || task.completed_by.is_some();
                let markup = task_markups.get(idx).map(String::as_str).unwrap_or("");
                drop(pool);

                check_button.set_active(is_done);
                check_button.set_sensitive(can_mark);
                if is_done {
                    label.set_markup(&format!("<s>{markup}</s>"));
                    label.add_css_class("dim-label");
                } else {
                    label.set_markup(markup);
                    label.remove_css_class("dim-label");
                }
                check_button.set_visible(true);

                if let Some(row) = imp.task_pool.borrow().get(idx) {
                    row.updating.set(false);
                }
            } else {
                drop(pool);
                check_button.set_visible(false);
            }
        }

        let footer = utils::escape(&gettext_f(
            "{done}/{total} completed",
            &[
                ("done", &done_tasks.to_string()),
                ("total", &total_tasks.to_string()),
            ],
        ));
        if let Some(bubble) = imp.bubble.borrow().clone() {
            bubble.set_label(footer);
        }
    }

    fn ensure_task_pool(&self, needed: usize) {
        let imp = self.imp();
        let current = imp.task_pool.borrow().len();
        if current >= needed {
            return;
        }
        let Some(tasks_box) = imp.tasks_box.borrow().clone() else {
            return;
        };

        let mut new_rows = Vec::with_capacity(needed - current);
        for pool_idx in current..needed {
            let label = gtk::Label::builder()
                .use_markup(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.0)
                .hexpand(true)
                .build();

            let check_button = gtk::CheckButton::builder().child(&label).build();
            check_button.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |btn| {
                    obj.on_task_toggled(pool_idx, btn.is_active());
                }
            ));

            tasks_box.append(&check_button);
            new_rows.push(ChecklistTaskRow {
                check_button,
                label,
                task_id: Cell::new(0),
                updating: Cell::new(false),
            });
        }
        imp.task_pool.borrow_mut().extend(new_rows);
    }

    fn on_task_toggled(&self, pool_idx: usize, is_done: bool) {
        let imp = self.imp();
        let task_id = {
            let pool = imp.task_pool.borrow();
            let Some(row) = pool.get(pool_idx) else {
                return;
            };
            if row.updating.get() {
                return;
            }
            row.task_id.get()
        };

        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let chat_id = chat.id();
        let message_id = message.id();
        let client_id = chat.session_().client_().id();

        let (done_ids, not_done_ids) = if is_done {
            (vec![task_id], Vec::new())
        } else {
            (Vec::new(), vec![task_id])
        };

        utils::spawn(async move {
            if let Err(e) = tdlib::functions::mark_checklist_tasks_as_done(
                chat_id,
                message_id,
                done_ids,
                not_done_ids,
                client_id,
            )
            .await
            {
                log::warn!("Failed to update checklist task {task_id} (msg={message_id}): {e:?}");
            }
        });
    }
}

mod contact_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageContact {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) content_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) avatar: RefCell<Option<adw::Avatar>>,
        pub(super) name_label: RefCell<Option<gtk::Label>>,
        pub(super) phone_label: RefCell<Option<gtk::Label>>,
        pub(super) phone_number: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageContact {
        const NAME: &'static str = "PaplMessageContact";
        type Type = super::MessageContact;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagecontact");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for MessageContact {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self.obj().set_message(&value.get::<model::Message>().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(old), Some(handler_id)) =
                (self.message.upgrade(), self.content_handler.take())
            {
                old.disconnect(handler_id);
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageContact {}
    impl ui::MessageBaseImpl for MessageContact {}
}

glib::wrapper! {
    pub(crate) struct MessageContact(ObjectSubclass<contact_imp::MessageContact>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageContact {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.content_handler.take()) {
            old.disconnect(handler_id);
        }

        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.update_from_message(message, false);
        }

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |msg| {
                obj.update_contact(msg);
            }
        ));
        imp.content_handler.replace(Some(handler_id));

        self.update_contact(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageContact {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) =
            (imp.message.upgrade(), imp.content_handler.take())
        {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble: ui::MessageBubble = glib::Object::new();
        bubble.add_css_class("contact");
        bubble.add_message_label_class("caption");
        bubble.add_message_label_class("dim-label");
        bubble.set_parent(self);

        let avatar = adw::Avatar::new(42, None, true);

        let name_label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        name_label.add_css_class("heading");

        let phone_label = gtk::Label::builder()
            .xalign(0.0)
            .selectable(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        phone_label.add_css_class("caption");
        phone_label.add_css_class("dim-label");

        let info_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        info_box.append(&name_label);
        info_box.append(&phone_label);

        let copy_button = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(gettext("Copy Phone Number"))
            .valign(gtk::Align::Center)
            .build();
        copy_button.add_css_class("flat");
        copy_button.add_css_class("circular");
        copy_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_copy_clicked();
            }
        ));

        let card_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_top(4)
            .margin_bottom(4)
            .width_request(210)
            .build();
        card_box.append(&avatar);
        card_box.append(&info_box);
        card_box.append(&copy_button);

        bubble.set_prefix(Some(card_box.upcast_ref()));

        imp.bubble.replace(Some(bubble));
        imp.avatar.replace(Some(avatar));
        imp.name_label.replace(Some(name_label));
        imp.phone_label.replace(Some(phone_label));
    }

    fn update_contact(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageContact(data) = message.content().0 else {
            return;
        };
        let contact = data.contact;
        let full_name = format!("{} {}", contact.first_name, contact.last_name)
            .trim()
            .to_string();
        let display_name = if full_name.is_empty() {
            contact.phone_number.clone()
        } else {
            full_name
        };

        let phone_display = format_phone(&contact.phone_number);

        let imp = self.imp();
        imp.phone_number.replace(contact.phone_number);

        if let Some(avatar) = imp.avatar.borrow().clone() {
            avatar.set_text(Some(&display_name));
        }
        if let Some(name_label) = imp.name_label.borrow().clone() {
            name_label.set_label(&display_name);
        }
        if let Some(phone_label) = imp.phone_label.borrow().clone() {
            phone_label.set_label(&phone_display);
        }
        if let Some(bubble) = imp.bubble.borrow().clone() {
            bubble.set_label(utils::escape(&gettext("Contact")));
        }
    }

    fn on_copy_clicked(&self) {
        let phone = self.imp().phone_number.borrow().clone();
        if phone.is_empty() {
            return;
        }
        let formatted = format_phone(&phone);
        self.clipboard().set_text(&formatted);
        if self.ancestor(adw::ToastOverlay::static_type()).is_some() {
            utils::show_toast(self, gettext("Phone number copied"));
        }
    }
}

fn format_phone(phone: &str) -> String {
    let trimmed = phone.trim();
    if trimmed.is_empty() || trimmed.starts_with('+') {
        trimmed.to_string()
    } else {
        format!("+{trimmed}")
    }
}

mod dice_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageDice {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) content_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) emoji_label: RefCell<Option<gtk::Label>>,
        pub(super) value_label: RefCell<Option<gtk::Label>>,
        pub(super) desc_label: RefCell<Option<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageDice {
        const NAME: &'static str = "PaplMessageDice";
        type Type = super::MessageDice;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagedice");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for MessageDice {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self.obj().set_message(&value.get::<model::Message>().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(old), Some(handler_id)) =
                (self.message.upgrade(), self.content_handler.take())
            {
                old.disconnect(handler_id);
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageDice {}
    impl ui::MessageBaseImpl for MessageDice {}
}

glib::wrapper! {
    pub(crate) struct MessageDice(ObjectSubclass<dice_imp::MessageDice>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageDice {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.content_handler.take()) {
            old.disconnect(handler_id);
        }

        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.update_from_message(message, false);
        }

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |msg| {
                obj.update_dice(msg);
            }
        ));
        imp.content_handler.replace(Some(handler_id));

        self.update_dice(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageDice {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) =
            (imp.message.upgrade(), imp.content_handler.take())
        {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble: ui::MessageBubble = glib::Object::new();
        bubble.add_css_class("dice");
        bubble.add_message_label_class("caption");
        bubble.add_message_label_class("dim-label");
        bubble.set_parent(self);

        let emoji_label = gtk::Label::builder()
            .use_markup(true)
            .valign(gtk::Align::Center)
            .build();

        let value_label = gtk::Label::builder().xalign(0.0).build();
        value_label.add_css_class("heading");

        let desc_label = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();
        desc_label.add_css_class("caption");
        desc_label.add_css_class("dim-label");

        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .valign(gtk::Align::Center)
            .build();
        text_box.append(&value_label);
        text_box.append(&desc_label);

        let row_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        row_box.append(&emoji_label);
        row_box.append(&text_box);

        bubble.set_prefix(Some(row_box.upcast_ref()));

        imp.bubble.replace(Some(bubble));
        imp.emoji_label.replace(Some(emoji_label));
        imp.value_label.replace(Some(value_label));
        imp.desc_label.replace(Some(desc_label));
    }

    fn update_dice(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageDice(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();

        let (value_text, desc_text) = describe_dice_roll(&data.emoji, data.value);
        let escaped_emoji = utils::escape(&data.emoji);

        if let Some(emoji_label) = imp.emoji_label.borrow().clone() {
            emoji_label.set_markup(&format!("<span size='32000'>{escaped_emoji}</span>"));
        }
        if let Some(value_label) = imp.value_label.borrow().clone() {
            value_label.set_label(&value_text);
        }
        if let Some(desc_label) = imp.desc_label.borrow().clone() {
            desc_label.set_label(&desc_text);
        }
        if let Some(bubble) = imp.bubble.borrow().clone() {
            bubble.set_label(utils::escape(&gettext("Dice")));
        }
    }
}

fn describe_dice_roll(emoji: &str, value: i32) -> (String, String) {
    if value <= 0 {
        return (gettext("Rolling…"), gettext("Waiting for result"));
    }

    let value_str = value.to_string();
    let title = gettext_f("Rolled {value}", &[("value", &value_str)]);
    let desc = match emoji {
        "🎲" => match value {
            6 => gettext("Highest roll!"),
            1 => gettext("Snake eyes"),
            _ => gettext_f("Die landed on {value}", &[("value", &value_str)]),
        },
        "🎯" => match value {
            6 => gettext("Bullseye!"),
            1 => gettext("Missed the target"),
            _ => gettext_f("Ring {value} of 6", &[("value", &value_str)]),
        },
        "🏀" => match value {
            4 | 5 => gettext("Swish!"),
            6 => gettext("Stuck on the rim and went in!"),
            _ => gettext("Missed the hoop"),
        },
        "⚽" => match value {
            3..=5 => gettext("Goal!"),
            6 => gettext("Top corner goal!"),
            _ => gettext("Missed the goal"),
        },
        "🎳" => match value {
            6 => gettext("Strike!"),
            1 => gettext("Gutter ball"),
            _ => gettext_f("Knocked down {value} pins", &[("value", &value_str)]),
        },
        "🎰" => {
            let v = (value - 1).max(0);
            const REELS: [&str; 4] = ["🍒", "🍋", "🍇", "7️⃣"];
            let r1 = REELS[(v & 3) as usize];
            let r2 = REELS[((v >> 2) & 3) as usize];
            let r3 = REELS[((v >> 4) & 3) as usize];
            let combo = format!("{r1} {r2} {r3}");
            if value == 64 {
                return (combo, gettext("Jackpot!"));
            } else if r1 == r2 && r2 == r3 {
                return (combo, gettext("Three of a kind!"));
            }
            return (combo, gettext("Slot machine roll"));
        }
        _ => gettext_f("Roll result: {value}", &[("value", &value_str)]),
    };

    (title, desc)
}
