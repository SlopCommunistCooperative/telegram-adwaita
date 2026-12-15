use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;

#[derive(Debug)]
struct ReactionChip {
    container: gtk::FlowBoxChild,
    button: gtk::Button,
    emoji_label: gtk::Label,
    custom_icon: ui::CustomEmojiIcon,
    count_label: gtk::Label,
    reaction_type: RefCell<Option<tdlib::enums::ReactionType>>,
    is_chosen: Cell<bool>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::MessageReactionsBar)]
    pub(crate) struct MessageReactionsBar {
        #[property(get, set = Self::set_always_show_add)]
        pub(super) always_show_add: Cell<bool>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) interaction_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) flow_box: RefCell<Option<gtk::FlowBox>>,
        pub(super) chip_pool: RefCell<Vec<ReactionChip>>,
        pub(super) add_button: RefCell<Option<gtk::Button>>,
        pub(super) add_container: RefCell<Option<gtk::FlowBoxChild>>,
        pub(super) picker_popover: RefCell<Option<gtk::Popover>>,
        pub(super) picker_flow: RefCell<Option<gtk::FlowBox>>,
        pub(super) picker_status_label: RefCell<Option<gtk::Label>>,
        pub(super) picker_loaded_msg_id: Cell<Option<(i64, i64)>>,
        pub(super) picker_generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReactionsBar {
        const NAME: &'static str = "PaplMessageReactionsBar";
        type Type = super::MessageReactionsBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagereactionsbar");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for MessageReactionsBar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                let mut props = Self::derived_properties().to_vec();
                props.push(
                    glib::ParamSpecObject::builder::<model::Message>("message")
                        .explicit_notify()
                        .build(),
                );
                props
            })
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self
                    .obj()
                    .set_message(value.get::<Option<model::Message>>().unwrap().as_ref()),
                _ => self.derived_set_property(id, value, pspec),
            }
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => self.derived_property(id, pspec),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(msg), Some(handler_id)) =
                (self.message.upgrade(), self.interaction_handler.take())
            {
                msg.interaction_info().disconnect(handler_id);
            }
            if let Some(popover) = self.picker_popover.take() {
                popover.popdown();
                popover.unparent();
            }
            self.chip_pool.borrow_mut().clear();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageReactionsBar {}

    impl MessageReactionsBar {
        fn set_always_show_add(&self, value: bool) {
            if self.always_show_add.get() == value {
                return;
            }
            self.always_show_add.set(value);
            self.obj().refresh_reactions();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageReactionsBar(ObjectSubclass<imp::MessageReactionsBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MessageReactionsBar {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageReactionsBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    #[allow(dead_code)]
    pub(crate) fn message(&self) -> Option<model::Message> {
        self.imp().message.upgrade()
    }

    pub(crate) fn set_message(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        let old_message = imp.message.upgrade();
        if old_message.as_ref() == message {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.interaction_handler.take()) {
            old.interaction_info().disconnect(handler_id);
        }

        if let Some(popover) = imp.picker_popover.borrow().as_ref() {
            popover.popdown();
        }
        imp.picker_loaded_msg_id.set(None);

        imp.message.set(message);

        if let Some(message) = message {
            let handler_id = message.interaction_info().connect_reactions_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.refresh_reactions();
                }
            ));
            imp.interaction_handler.replace(Some(handler_id));
        }

        self.refresh_reactions();
        self.notify("message");
    }

    pub(crate) fn open_picker(&self) {
        self.set_visible(true);
        let popover = self.ensure_picker_popover();
        popover.popup();
    }

    fn ensure_picker_popover(&self) -> gtk::Popover {
        let imp = self.imp();
        if let Some(popover) = imp.picker_popover.borrow().clone() {
            return popover;
        }

        let picker_flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .row_spacing(4)
            .column_spacing(4)
            .min_children_per_line(4)
            .max_children_per_line(7)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();

        let status_label = gtk::Label::builder()
            .label(gettext("Loading reactions…"))
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .build();
        status_label.add_css_class("dim-label");
        status_label.add_css_class("caption");

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(220)
            .child(&picker_flow)
            .build();

        let popover_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        popover_box.append(&status_label);
        popover_box.append(&scrolled);

        let popover = gtk::Popover::builder().child(&popover_box).build();
        if let Some(add_button) = imp.add_button.borrow().clone() {
            popover.set_parent(&add_button);
        } else {
            popover.set_parent(self);
        }
        popover.connect_visible_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |pop| {
                if pop.is_visible() {
                    obj.ensure_available_reactions_loaded();
                } else {
                    obj.refresh_reactions();
                }
            }
        ));

        imp.picker_popover.replace(Some(popover.clone()));
        imp.picker_flow.replace(Some(picker_flow));
        imp.picker_status_label.replace(Some(status_label));
        popover
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let flow_box = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(false)
            .row_spacing(4)
            .column_spacing(4)
            .min_children_per_line(1)
            .max_children_per_line(12)
            .valign(gtk::Align::Start)
            .build();
        flow_box.set_parent(self);

        let add_button = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(gettext("Add Reaction"))
            .build();
        add_button.add_css_class("circular");
        add_button.add_css_class("flat");
        add_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.open_picker();
            }
        ));

        let add_container = gtk::FlowBoxChild::builder()
            .child(&add_button)
            .focusable(false)
            .build();
        flow_box.append(&add_container);

        imp.flow_box.replace(Some(flow_box));
        imp.add_button.replace(Some(add_button));
        imp.add_container.replace(Some(add_container));
    }

    fn refresh_reactions(&self) {
        let imp = self.imp();
        let reactions = imp
            .message
            .upgrade()
            .map(|m| m.interaction_info().reactions())
            .unwrap_or_default();

        let has_reactions = !reactions.is_empty();
        let popover_open = imp
            .picker_popover
            .borrow()
            .as_ref()
            .is_some_and(|p| p.is_visible());
        self.set_visible(has_reactions || imp.always_show_add.get() || popover_open);

        let flow_box = imp.flow_box.borrow().clone();
        let Some(flow_box) = flow_box else {
            return;
        };

        // Ensure enough pooled chips exist (inserted before the `+` button).
        let current_pool_len = imp.chip_pool.borrow().len();
        if current_pool_len < reactions.len() {
            let add_idx = imp
                .add_container
                .borrow()
                .as_ref()
                .map(|c| c.index())
                .unwrap_or(-1);
            let mut new_chips = Vec::with_capacity(reactions.len() - current_pool_len);
            for idx in current_pool_len..reactions.len() {
                let chip = self.create_chip(idx);
                if add_idx >= 0 {
                    flow_box.insert(&chip.container, idx as i32);
                } else {
                    flow_box.append(&chip.container);
                }
                new_chips.push(chip);
            }
            imp.chip_pool.borrow_mut().extend(new_chips);
        }

        // Bind data to pooled chips without keeping RefCell borrowed across GTK calls.
        let session = imp.message.upgrade().map(|m| m.chat_().session_());
        let pool_len = imp.chip_pool.borrow().len();
        for idx in 0..pool_len {
            let binding = imp.chip_pool.borrow();
            let chip = &binding[idx];
            let container = chip.container.clone();
            let button = chip.button.clone();
            let emoji_label = chip.emoji_label.clone();
            let custom_icon = chip.custom_icon.clone();
            let count_label = chip.count_label.clone();

            if let Some(info) = reactions.get(idx) {
                chip.reaction_type.replace(Some(info.reaction_type.clone()));
                chip.is_chosen.set(info.is_chosen);
                let custom_emoji_id = info.custom_emoji_id();
                let emoji_text = info.display_label();
                let count_text = info.total_count.to_string();
                let is_chosen = info.is_chosen;
                drop(binding);

                if let (Some(cid), Some(sess)) = (custom_emoji_id, session.as_ref()) {
                    emoji_label.set_visible(false);
                    custom_icon.set_visible(true);
                    custom_icon.set_custom_emoji(cid, sess, Some("✨"));
                } else {
                    custom_icon.set_visible(false);
                    custom_icon.clear();
                    emoji_label.set_label(&emoji_text);
                    emoji_label.set_visible(true);
                }
                count_label.set_label(&count_text);
                if is_chosen {
                    button.add_css_class("suggested-action");
                } else {
                    button.remove_css_class("suggested-action");
                }
                container.set_visible(true);
            } else {
                chip.reaction_type.replace(None);
                chip.is_chosen.set(false);
                drop(binding);
                custom_icon.set_visible(false);
                custom_icon.clear();
                container.set_visible(false);
            }
        }
    }

    fn create_chip(&self, chip_index: usize) -> ReactionChip {
        let emoji_label = gtk::Label::new(None);
        let custom_icon = ui::CustomEmojiIcon::with_size(18);
        custom_icon.set_visible(false);
        let count_label = gtk::Label::new(None);
        count_label.add_css_class("caption");
        count_label.add_css_class("numeric");

        let content_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        content_box.append(&emoji_label);
        content_box.append(&custom_icon);
        content_box.append(&count_label);

        let button = gtk::Button::builder().child(&content_box).build();
        button.add_css_class("pill");

        button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_chip_clicked(chip_index);
            }
        ));

        let container = gtk::FlowBoxChild::builder()
            .child(&button)
            .focusable(false)
            .build();

        ReactionChip {
            container,
            button,
            emoji_label,
            custom_icon,
            count_label,
            reaction_type: RefCell::new(None),
            is_chosen: Cell::new(false),
        }
    }

    fn on_chip_clicked(&self, chip_index: usize) {
        let (reaction_type, is_chosen) = {
            let pool = self.imp().chip_pool.borrow();
            let Some(chip) = pool.get(chip_index) else {
                return;
            };
            let reaction = chip.reaction_type.borrow().clone();
            (reaction, chip.is_chosen.get())
        };

        let Some(reaction_type) = reaction_type else {
            return;
        };
        self.toggle_reaction(reaction_type, is_chosen);
    }

    fn toggle_reaction(&self, reaction_type: tdlib::enums::ReactionType, currently_chosen: bool) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let chat_id = chat.id();
        let message_id = message.id();
        let client_id = chat.session_().client_().id();

        utils::spawn(async move {
            let res = if currently_chosen {
                tdlib::functions::remove_message_reaction(
                    chat_id,
                    message_id,
                    reaction_type,
                    client_id,
                )
                .await
            } else {
                tdlib::functions::add_message_reaction(
                    chat_id,
                    message_id,
                    reaction_type,
                    false,
                    true,
                    client_id,
                )
                .await
            };
            if let Err(e) = res {
                log::warn!("Failed to toggle reaction on message {message_id}: {e:?}");
            }
        });
    }

    fn ensure_available_reactions_loaded(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let chat_id = chat.id();
        let message_id = message.id();
        let key = (chat_id, message_id);

        if imp.picker_loaded_msg_id.get() == Some(key) {
            return;
        }

        let gen = imp.picker_generation.get().wrapping_add(1);
        imp.picker_generation.set(gen);

        if let Some(label) = imp.picker_status_label.borrow().as_ref() {
            label.set_label(&gettext("Loading reactions…"));
            label.set_visible(true);
        }
        if let Some(flow) = imp.picker_flow.borrow().clone() {
            flow.remove_all();
        }

        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let res = tdlib::functions::get_message_available_reactions(
                    chat_id,
                    message_id,
                    8,
                    client_id,
                )
                .await;

                if obj.imp().picker_generation.get() != gen {
                    return;
                }

                match res {
                    Ok(tdlib::enums::AvailableReactions::AvailableReactions(avail)) => {
                        obj.populate_picker(key, avail);
                    }
                    Err(e) => {
                        log::warn!("Failed to load available reactions: {e:?}");
                        if let Some(label) = obj.imp().picker_status_label.borrow().as_ref() {
                            label.set_label(&gettext("Reactions unavailable"));
                            label.set_visible(true);
                        }
                    }
                }
            }
        ));
    }

    fn populate_picker(
        &self,
        key: (i64, i64),
        avail: tdlib::types::AvailableReactions,
    ) {
        let imp = self.imp();
        let flow = imp.picker_flow.borrow().clone();
        let status_label = imp.picker_status_label.borrow().clone();
        let Some(flow) = flow else {
            return;
        };

        flow.remove_all();

        let mut unique: Vec<tdlib::enums::ReactionType> = Vec::new();
        for item in avail
            .top_reactions
            .into_iter()
            .chain(avail.recent_reactions)
            .chain(avail.popular_reactions)
        {
            if !unique.contains(&item.r#type) {
                unique.push(item.r#type);
            }
        }

        if unique.is_empty() {
            if let Some(label) = status_label {
                label.set_label(&gettext("No reactions available"));
                label.set_visible(true);
            }
            imp.picker_loaded_msg_id.set(Some(key));
            return;
        }

        if let Some(label) = status_label {
            label.set_visible(false);
        }

        let session = imp.message.upgrade().map(|m| m.chat_().session_());
        for reaction_type in unique {
            let btn = match (&reaction_type, session.as_ref()) {
                (tdlib::enums::ReactionType::CustomEmoji(data), Some(sess)) => {
                    let icon = ui::CustomEmojiIcon::with_size(22);
                    icon.set_custom_emoji(data.custom_emoji_id, sess, Some("✨"));
                    gtk::Button::builder().child(&icon).build()
                }
                _ => {
                    let label_text =
                        model::MessageInteractionInfo::reaction_display_label(&reaction_type);
                    gtk::Button::builder().label(&label_text).build()
                }
            };
            btn.add_css_class("flat");
            btn.add_css_class("circular");

            btn.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    if let Some(popover) = obj.imp().picker_popover.borrow().as_ref() {
                        popover.popdown();
                    }
                    let currently_chosen = obj
                        .imp()
                        .message
                        .upgrade()
                        .map(|m| {
                            m.interaction_info()
                                .reactions()
                                .iter()
                                .any(|r| r.reaction_type == reaction_type && r.is_chosen)
                        })
                        .unwrap_or(false);
                    obj.toggle_reaction(reaction_type.clone(), currently_chosen);
                }
            ));

            let child = gtk::FlowBoxChild::builder()
                .child(&btn)
                .focusable(false)
                .build();
            flow.append(&child);
        }

        imp.picker_loaded_msg_id.set(Some(key));
    }
}
