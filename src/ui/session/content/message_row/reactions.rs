use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;

const CHIP_ICON_SIZE: i32 = 18;
const PICKER_ICON_SIZE: i32 = 24;
const QUICK_STRIP_MAX: usize = 7;

#[derive(Debug)]
struct ReactionChip {
    button: gtk::Button,
    icon: ui::CustomEmojiIcon,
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
        pub(super) wrap_box: RefCell<Option<adw::WrapBox>>,
        pub(super) chip_pool: RefCell<Vec<ReactionChip>>,
        pub(super) add_button: RefCell<Option<gtk::Button>>,
        pub(super) picker_popover: RefCell<Option<gtk::Popover>>,
        pub(super) picker_quick_bar: RefCell<Option<gtk::Box>>,
        pub(super) picker_more_box: RefCell<Option<gtk::Box>>,
        pub(super) picker_more_wrap: RefCell<Option<adw::WrapBox>>,
        pub(super) picker_custom_section: RefCell<Option<gtk::Box>>,
        pub(super) picker_custom_wrap: RefCell<Option<adw::WrapBox>>,
        pub(super) picker_status_label: RefCell<Option<gtk::Label>>,
        pub(super) picker_loaded_msg_id: Cell<Option<(i64, i64)>>,
        pub(super) picker_generation: Cell<u64>,
        pub(super) are_tags: Cell<bool>,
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
                    .set_message(value.get::<Option<model::Message>>().ok().flatten().as_ref()),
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
        imp.are_tags.set(false);
        imp.message.set(message);

        if let Some(message) = message {
            let handler_id = message.interaction_info().connect_reactions_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().picker_loaded_msg_id.set(None);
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

    fn build_ui(&self) {
        let imp = self.imp();

        let wrap_box = adw::WrapBox::builder()
            .child_spacing(5)
            .line_spacing(4)
            .valign(gtk::Align::Start)
            .build();
        wrap_box.set_parent(self);

        let add_button = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(gettext("Add Reaction"))
            .focus_on_click(false)
            .css_classes(["flat", "reaction-add-button"])
            .build();
        add_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.open_picker();
            }
        ));
        wrap_box.append(&add_button);

        imp.wrap_box.replace(Some(wrap_box));
        imp.add_button.replace(Some(add_button));
    }

    fn ensure_picker_popover(&self) -> gtk::Popover {
        let imp = self.imp();
        if let Some(popover) = imp.picker_popover.borrow().clone() {
            return popover;
        }

        let quick_bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .css_classes(["reaction-quick-strip"])
            .build();

        let status_label = gtk::Label::builder()
            .label(gettext("Loading reactions…"))
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(10)
            .margin_end(10)
            .css_classes(["dim-label", "caption"])
            .build();

        let more_wrap = adw::WrapBox::builder()
            .child_spacing(4)
            .line_spacing(4)
            .build();

        let custom_header = gtk::Label::builder()
            .label(gettext("Your Custom Emoji"))
            .xalign(0.0)
            .margin_top(6)
            .css_classes(["dim-label", "caption", "heading"])
            .build();

        let custom_wrap = adw::WrapBox::builder()
            .child_spacing(4)
            .line_spacing(4)
            .build();

        let custom_section = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .build();
        custom_section.append(&custom_header);
        custom_section.append(&custom_wrap);

        let more_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(4)
            .margin_end(4)
            .build();
        more_box.append(&more_wrap);
        more_box.append(&custom_section);

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(220)
            .min_content_width(272)
            .child(&more_box)
            .build();

        let popover_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        popover_box.append(&quick_bar);
        popover_box.append(&status_label);
        popover_box.append(&scrolled);

        let popover = gtk::Popover::builder()
            .css_classes(["reaction-picker-popover"])
            .child(&popover_box)
            .build();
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
        imp.picker_quick_bar.replace(Some(quick_bar));
        imp.picker_more_box.replace(Some(more_box));
        imp.picker_more_wrap.replace(Some(more_wrap));
        imp.picker_custom_section.replace(Some(custom_section));
        imp.picker_custom_wrap.replace(Some(custom_wrap));
        imp.picker_status_label.replace(Some(status_label));
        popover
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
        let visible = has_reactions || imp.always_show_add.get() || popover_open;
        if self.is_visible() != visible {
            self.set_visible(visible);
        }

        let Some(wrap_box) = imp.wrap_box.borrow().clone() else {
            return;
        };
        let add_button = imp.add_button.borrow().clone();

        // Ensure enough pooled chips exist, kept ahead of the `+` button.
        let current_pool_len = imp.chip_pool.borrow().len();
        if current_pool_len < reactions.len() {
            let mut new_chips = Vec::with_capacity(reactions.len() - current_pool_len);
            for idx in current_pool_len..reactions.len() {
                let chip = self.create_chip(idx);
                if let Some(ref add_btn) = add_button {
                    wrap_box.insert_child_after(&chip.button, add_btn.prev_sibling().as_ref());
                } else {
                    wrap_box.append(&chip.button);
                }
                new_chips.push(chip);
            }
            imp.chip_pool.borrow_mut().extend(new_chips);
        }

        let session = imp.message.upgrade().map(|m| m.chat_().session_());
        let pool_len = imp.chip_pool.borrow().len();
        for idx in 0..pool_len {
            let binding = imp.chip_pool.borrow();
            let chip = &binding[idx];
            let button = chip.button.clone();
            let icon = chip.icon.clone();
            let count_label = chip.count_label.clone();

            if let Some(info) = reactions.get(idx) {
                chip.reaction_type.replace(Some(info.reaction_type.clone()));
                chip.is_chosen.set(info.is_chosen);
                let reaction_type = info.reaction_type.clone();
                let count_text = utils::format_compact_count(info.total_count);
                let is_chosen = info.is_chosen;
                drop(binding);

                bind_reaction_icon(&icon, &reaction_type, session.as_ref());
                count_label.set_label(&count_text);
                count_label.set_visible(!count_text.is_empty());

                if is_chosen {
                    if !button.has_css_class("chosen") {
                        button.add_css_class("chosen");
                    }
                } else if button.has_css_class("chosen") {
                    button.remove_css_class("chosen");
                }
                if !button.is_visible() {
                    button.set_visible(true);
                }
            } else {
                chip.reaction_type.replace(None);
                chip.is_chosen.set(false);
                drop(binding);
                icon.clear();
                if button.is_visible() {
                    button.set_visible(false);
                }
            }
        }
    }

    fn create_chip(&self, chip_index: usize) -> ReactionChip {
        let icon = ui::CustomEmojiIcon::with_size(CHIP_ICON_SIZE);
        let count_label = gtk::Label::builder()
            .css_classes(["reaction-count", "numeric"])
            .build();

        let content_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(5)
            .valign(gtk::Align::Center)
            .build();
        content_box.append(&icon);
        content_box.append(&count_label);

        let button = gtk::Button::builder()
            .child(&content_box)
            .focus_on_click(false)
            .css_classes(["flat", "reaction-chip"])
            .build();

        button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_chip_clicked(chip_index);
            }
        ));

        ReactionChip {
            button,
            icon,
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

        if let Some(reaction_type) = reaction_type {
            self.toggle_reaction(reaction_type, is_chosen);
        }
    }

    fn toggle_reaction(&self, reaction_type: tdlib::enums::ReactionType, currently_chosen: bool) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let message_id = message.id();
        let update_recent = !self.imp().are_tags.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let res = match reaction_type {
                    tdlib::enums::ReactionType::Paid => {
                        chat.add_pending_paid_reaction(message_id, 1).await
                    }
                    other => {
                        if currently_chosen {
                            chat.remove_reaction(message_id, other).await
                        } else {
                            chat.add_reaction(message_id, other, false, update_recent)
                                .await
                        }
                    }
                };
                if let Err(e) = res {
                    log::warn!("Failed to toggle reaction on message {message_id}: {e:?}");
                    utils::show_toast(&obj, e.message);
                }
            }
        ));
    }

    fn ensure_available_reactions_loaded(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let key = (chat.id(), message.id());

        if imp.picker_loaded_msg_id.get() == Some(key) {
            return;
        }

        let gen = imp.picker_generation.get().wrapping_add(1);
        imp.picker_generation.set(gen);

        if let Some(label) = imp.picker_status_label.borrow().as_ref() {
            label.set_label(&gettext("Loading reactions…"));
            label.set_visible(true);
        }
        clear_picker_containers(imp);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let res = chat.get_available_reactions(key.1).await;
                if obj.imp().picker_generation.get() != gen {
                    return;
                }
                match res {
                    Ok(avail) => obj.populate_picker(key, avail, gen),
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
        gen: u64,
    ) {
        let imp = self.imp();
        imp.are_tags.set(avail.are_tags);
        clear_picker_containers(imp);

        let quick_bar = imp.picker_quick_bar.borrow().clone();
        let more_wrap = imp.picker_more_wrap.borrow().clone();
        let status_label = imp.picker_status_label.borrow().clone();
        let (Some(quick_bar), Some(more_wrap)) = (quick_bar, more_wrap) else {
            return;
        };

        if let Some(reason) = avail.unavailability_reason {
            if let Some(label) = status_label {
                let msg = match reason {
                    tdlib::enums::ReactionUnavailabilityReason::Guest => {
                        gettext("Join this chat to add reactions")
                    }
                    tdlib::enums::ReactionUnavailabilityReason::AnonymousAdministrator => {
                        gettext("Anonymous admins cannot react here")
                    }
                };
                label.set_label(&msg);
                label.set_visible(true);
            }
            imp.picker_loaded_msg_id.set(Some(key));
            return;
        }

        let mut unique: Vec<tdlib::types::AvailableReaction> = Vec::new();
        for item in avail
            .top_reactions
            .into_iter()
            .chain(avail.recent_reactions)
            .chain(avail.popular_reactions)
        {
            if !unique.iter().any(|u| u.r#type == item.r#type) {
                unique.push(item);
            }
        }

        if unique.is_empty() && !avail.allow_custom_emoji {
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

        let chosen_reactions: Vec<tdlib::enums::ReactionType> = imp
            .message
            .upgrade()
            .map(|m| {
                m.interaction_info()
                    .reactions()
                    .into_iter()
                    .filter(|r| r.is_chosen)
                    .map(|r| r.reaction_type)
                    .collect()
            })
            .unwrap_or_default();
        let session = imp.message.upgrade().map(|m| m.chat_().session_());

        for (idx, item) in unique.into_iter().enumerate() {
            let is_chosen = chosen_reactions.contains(&item.r#type);
            let btn = self.build_picker_reaction_button(
                item.r#type,
                is_chosen,
                item.needs_premium,
                session.as_ref(),
            );
            if idx < QUICK_STRIP_MAX {
                quick_bar.append(&btn);
            } else {
                more_wrap.append(&btn);
            }
        }

        // Load the user's installed Telegram custom emoji sets when allowed.
        if avail.allow_custom_emoji {
            if let Some(sess) = session {
                self.load_custom_emoji_reactions(sess, chosen_reactions, gen);
            }
        }

        imp.picker_loaded_msg_id.set(Some(key));
    }

    fn load_custom_emoji_reactions(
        &self,
        session: model::ClientStateSession,
        chosen_reactions: Vec<tdlib::enums::ReactionType>,
        gen: u64,
    ) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let Ok(sets) = session
                    .get_installed_sticker_sets(tdlib::enums::StickerType::CustomEmoji)
                    .await
                else {
                    return;
                };
                if obj.imp().picker_generation.get() != gen {
                    return;
                }
                let Some(custom_wrap) = obj.imp().picker_custom_wrap.borrow().clone() else {
                    return;
                };
                let Some(custom_section) = obj.imp().picker_custom_section.borrow().clone() else {
                    return;
                };

                let mut added = 0usize;
                for set in sets.into_iter().take(6) {
                    let Ok(full_set) = session.get_sticker_set(set.id).await else {
                        continue;
                    };
                    if obj.imp().picker_generation.get() != gen {
                        return;
                    }
                    for sticker in full_set.stickers.into_iter().take(16) {
                        let tdlib::enums::StickerFullType::CustomEmoji(meta) = &sticker.full_type
                        else {
                            continue;
                        };
                        let rtype = tdlib::enums::ReactionType::CustomEmoji(
                            tdlib::types::ReactionTypeCustomEmoji {
                                custom_emoji_id: meta.custom_emoji_id,
                            },
                        );
                        let is_chosen = chosen_reactions.contains(&rtype);
                        let btn =
                            obj.build_picker_reaction_button(rtype, is_chosen, false, Some(&session));
                        custom_wrap.append(&btn);
                        added += 1;
                        if added >= 48 {
                            break;
                        }
                    }
                    if added >= 48 {
                        break;
                    }
                }
                custom_section.set_visible(added > 0);
            }
        ));
    }

    fn build_picker_reaction_button(
        &self,
        reaction_type: tdlib::enums::ReactionType,
        is_chosen: bool,
        needs_premium: bool,
        session: Option<&model::ClientStateSession>,
    ) -> gtk::Button {
        let icon = ui::CustomEmojiIcon::with_size(PICKER_ICON_SIZE);
        bind_reaction_icon(&icon, &reaction_type, session);

        let child: gtk::Widget = if needs_premium {
            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&icon));
            let lock = gtk::Image::builder()
                .icon_name("tg-lock-symbolic")
                .pixel_size(10)
                .halign(gtk::Align::End)
                .valign(gtk::Align::End)
                .css_classes(["reaction-lock-badge"])
                .build();
            overlay.add_overlay(&lock);
            overlay.upcast()
        } else {
            icon.upcast()
        };

        let mut classes = vec!["flat", "circular", "reaction-picker-button"];
        if is_chosen {
            classes.push("chosen");
        }
        let btn = gtk::Button::builder()
            .child(&child)
            .focus_on_click(false)
            .css_classes(classes)
            .build();
        if needs_premium {
            btn.set_tooltip_text(Some(&gettext("Requires Telegram Premium")));
        }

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

        btn
    }
}

fn bind_reaction_icon(
    icon: &ui::CustomEmojiIcon,
    reaction_type: &tdlib::enums::ReactionType,
    session: Option<&model::ClientStateSession>,
) {
    match (reaction_type, session) {
        (tdlib::enums::ReactionType::CustomEmoji(data), Some(sess)) => {
            icon.set_custom_emoji(data.custom_emoji_id, sess, Some("✨"));
        }
        (tdlib::enums::ReactionType::Emoji(data), Some(sess)) => {
            icon.set_emoji_reaction(&data.emoji, sess);
        }
        (other, _) => {
            let label = model::MessageInteractionInfo::reaction_display_label(other);
            icon.set_fallback_text(&label);
        }
    }
}

fn clear_picker_containers(imp: &imp::MessageReactionsBar) {
    if let Some(bar) = imp.picker_quick_bar.borrow().as_ref() {
        while let Some(child) = bar.first_child() {
            bar.remove(&child);
        }
    }
    if let Some(wrap) = imp.picker_more_wrap.borrow().as_ref() {
        while let Some(child) = wrap.first_child() {
            wrap.remove(&child);
        }
    }
    if let Some(wrap) = imp.picker_custom_wrap.borrow().as_ref() {
        while let Some(child) = wrap.first_child() {
            wrap.remove(&child);
        }
    }
    if let Some(section) = imp.picker_custom_section.borrow().as_ref() {
        section.set_visible(false);
    }
}
