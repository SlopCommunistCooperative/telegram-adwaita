use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::texture_cache;
use crate::ui::components::custom_emoji::{CustomEmojiCache, CustomEmojiIcon};
use crate::ui::components::sticker::Sticker;
use crate::utils;

type EmojiCallback = Rc<dyn Fn(&str)>;
type CustomEmojiCallback = Rc<dyn Fn(i64, &str)>;
type StickerCallback = Rc<dyn Fn(tdlib::types::Sticker)>;
type AnimationCallback = Rc<dyn Fn(tdlib::types::Animation)>;

const PICKER_WIDTH: i32 = 368;
const PICKER_HEIGHT: i32 = 440;
const MAX_RECENT_EMOJIS: usize = 32;

#[derive(Clone)]
enum EmojiGridItem {
    TelegramSticker(tdlib::types::Sticker),
    StandardEmoji(String),
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct EmojiStickerPicker {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,

        pub(super) view_stack: RefCell<Option<adw::ViewStack>>,

        // Callbacks
        pub(super) on_emoji_picked: RefCell<Option<EmojiCallback>>,
        pub(super) on_custom_emoji_picked: RefCell<Option<CustomEmojiCallback>>,
        pub(super) on_sticker_picked: RefCell<Option<StickerCallback>>,
        pub(super) on_animation_picked: RefCell<Option<AnimationCallback>>,

        // Emoji tab (100% Telegram-server-backed + virtualized GtkGridView)
        pub(super) emoji_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) emoji_strip: RefCell<Option<gtk::Box>>,
        pub(super) emoji_title_label: RefCell<Option<gtk::Label>>,
        pub(super) emoji_status_label: RefCell<Option<gtk::Label>>,
        pub(super) emoji_store: RefCell<Option<gio::ListStore>>,
        pub(super) emoji_active_title: RefCell<String>,
        pub(super) emoji_active_items: RefCell<Vec<EmojiGridItem>>,
        pub(super) emoji_active_set_id: Cell<i64>,
        pub(super) emoji_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) recent_emojis: RefCell<VecDeque<EmojiGridItem>>,
        pub(super) custom_emoji_loaded: Cell<bool>,
        pub(super) emoji_load_gen: Cell<u64>,
        pub(super) emoji_search_gen: Cell<u64>,
        pub(super) emoji_search_timer: RefCell<Option<glib::SourceId>>,
        pub(super) custom_emoji_icons: RefCell<Vec<glib::WeakRef<CustomEmojiIcon>>>,

        // Stickers tab (virtualized GtkGridView — only ~20 visible cells exist at once)
        pub(super) sticker_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) sticker_pack_strip: RefCell<Option<gtk::Box>>,
        pub(super) sticker_pack_title: RefCell<Option<gtk::Label>>,
        pub(super) sticker_pack_preview_btn: RefCell<Option<gtk::Button>>,
        pub(super) sticker_status_label: RefCell<Option<gtk::Label>>,
        pub(super) sticker_store: RefCell<Option<gio::ListStore>>,
        pub(super) sticker_active_set_id: Cell<i64>,
        pub(super) sticker_active_title: RefCell<String>,
        pub(super) sticker_active_items: RefCell<Vec<tdlib::types::Sticker>>,
        pub(super) sticker_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) stickers_loaded: Cell<bool>,
        pub(super) sticker_load_gen: Cell<u64>,
        pub(super) sticker_search_gen: Cell<u64>,
        pub(super) sticker_search_timer: RefCell<Option<glib::SourceId>>,
        pub(super) sticker_widgets: RefCell<Vec<glib::WeakRef<Sticker>>>,

        // GIFs tab (virtualized GtkGridView — only ~12 visible cells exist at once)
        pub(super) gif_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) gif_store: RefCell<Option<gio::ListStore>>,
        pub(super) gif_status_label: RefCell<Option<gtk::Label>>,
        pub(super) saved_animations: RefCell<Vec<tdlib::types::Animation>>,
        pub(super) gifs_loaded: Cell<bool>,
        pub(super) gif_load_gen: Cell<u64>,
        /// At most ONE active hover-preview `MediaFile` in the entire GIF picker (prevents FD exhaustion).
        pub(super) active_gif_preview:
            RefCell<Option<(gtk::MediaFile, glib::WeakRef<gtk::Picture>, Option<gdk::Texture>)>>,
        pub(super) gif_hover_gen: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmojiStickerPicker {
        const NAME: &'static str = "PaplEmojiStickerPicker";
        type Type = super::EmojiStickerPicker;
        type ParentType = gtk::Popover;
    }

    impl ObjectImpl for EmojiStickerPicker {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.build_ui();

            obj.connect_closed(|picker| {
                picker.pause_animations();
            });

            obj.connect_visible_notify(|picker| {
                if picker.is_visible() {
                    picker.ensure_active_tab_loaded();
                } else {
                    picker.pause_animations();
                }
            });
        }

        fn dispose(&self) {
            if let Some(id) = self.emoji_search_timer.take() {
                id.remove();
            }
            if let Some(id) = self.sticker_search_timer.take() {
                id.remove();
            }
            self.obj().pause_animations();
        }
    }

    impl WidgetImpl for EmojiStickerPicker {
        fn map(&self) {
            self.parent_map();
            self.obj().ensure_active_tab_loaded();
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().pause_animations();
        }
    }

    impl PopoverImpl for EmojiStickerPicker {}
}

glib::wrapper! {
    /// Unified Emoji, Sticker, and GIF picker popover (`gtk::Popover` + `adw::ViewStack`).
    pub(crate) struct EmojiStickerPicker(ObjectSubclass<imp::EmojiStickerPicker>)
        @extends gtk::Widget, gtk::Popover,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::ShortcutManager;
}

impl EmojiStickerPicker {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        let picker: Self = glib::Object::new();
        picker.set_session(Some(session));
        picker
    }

    pub(crate) fn new_empty() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_session(&self, session: Option<&model::ClientStateSession>) {
        let imp = self.imp();
        let current = imp.session.upgrade();
        if current.as_ref() == session {
            return;
        }
        imp.session.set(session);
        self.refresh();
        if self.is_visible() || self.is_mapped() {
            self.ensure_active_tab_loaded();
        }
    }

    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        imp.custom_emoji_loaded.set(false);
        imp.stickers_loaded.set(false);
        imp.gifs_loaded.set(false);
    }

    pub(crate) fn set_active_tab(&self, tab_name: &str) {
        let stack = self.imp().view_stack.borrow().clone();
        if let Some(stack) = stack {
            stack.set_visible_child_name(tab_name);
        }
    }

    pub(crate) fn connect_emoji_picked<F: Fn(&str) + 'static>(&self, callback: F) {
        self.imp()
            .on_emoji_picked
            .replace(Some(Rc::new(callback)));
    }

    pub(crate) fn connect_custom_emoji_picked<F: Fn(i64, &str) + 'static>(&self, callback: F) {
        self.imp()
            .on_custom_emoji_picked
            .replace(Some(Rc::new(callback)));
    }

    pub(crate) fn connect_sticker_picked<F: Fn(tdlib::types::Sticker) + 'static>(
        &self,
        callback: F,
    ) {
        self.imp()
            .on_sticker_picked
            .replace(Some(Rc::new(callback)));
    }

    pub(crate) fn connect_animation_picked<F: Fn(tdlib::types::Animation) + 'static>(
        &self,
        callback: F,
    ) {
        self.imp()
            .on_animation_picked
            .replace(Some(Rc::new(callback)));
    }

    pub(crate) fn pause_animations(&self) {
        let imp = self.imp();

        let stickers = imp.sticker_widgets.borrow().clone();
        let mut live_stickers = Vec::with_capacity(stickers.len());
        for weak in stickers {
            if let Some(sticker) = weak.upgrade() {
                sticker.pause_animation();
                live_stickers.push(weak);
            }
        }
        imp.sticker_widgets.replace(live_stickers);

        let icons = imp.custom_emoji_icons.borrow().clone();
        let mut live_icons = Vec::with_capacity(icons.len());
        for weak in icons {
            if let Some(icon) = weak.upgrade() {
                icon.pause_animation();
                live_icons.push(weak);
            }
        }
        imp.custom_emoji_icons.replace(live_icons);

        self.clear_active_gif_preview();
    }

    fn clear_active_gif_preview(&self) {
        let imp = self.imp();
        imp.gif_hover_gen
            .set(imp.gif_hover_gen.get().wrapping_add(1));
        if let Some((media, weak_pic, fallback_tex)) = imp.active_gif_preview.take() {
            media.pause();
            media.clear();
            if let Some(pic) = weak_pic.upgrade() {
                pic.set_paintable(fallback_tex.as_ref());
            }
        }
    }

    fn build_ui(&self) {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .width_request(PICKER_WIDTH)
            .height_request(PICKER_HEIGHT)
            .build();

        let stack = adw::ViewStack::new();
        stack.set_vexpand(true);

        let switcher = adw::ViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_policy(adw::ViewSwitcherPolicy::Wide);

        let emoji_page = self.build_emoji_tab();
        let stickers_page = self.build_stickers_tab();
        let gifs_page = self.build_gifs_tab();

        stack.add_titled_with_icon(
            &emoji_page,
            Some("emoji"),
            &gettext("Emoji"),
            "face-smile-symbolic",
        );
        stack.add_titled_with_icon(
            &stickers_page,
            Some("stickers"),
            &gettext("Stickers"),
            "image-x-generic-symbolic",
        );
        stack.add_titled_with_icon(
            &gifs_page,
            Some("gifs"),
            &gettext("GIFs"),
            "video-x-generic-symbolic",
        );

        stack.connect_visible_child_name_notify(clone!(
            #[weak(rename_to = picker)]
            self,
            move |stack| {
                if stack.visible_child_name().as_deref() != Some("stickers") {
                    picker.pause_sticker_animations_only();
                }
                if stack.visible_child_name().as_deref() != Some("gifs") {
                    picker.pause_gif_animations_only();
                }
                picker.ensure_active_tab_loaded();
            }
        ));

        root.append(&switcher);
        root.append(&stack);

        self.imp().view_stack.replace(Some(stack));
        self.set_child(Some(&root));
    }

    fn pause_sticker_animations_only(&self) {
        let imp = self.imp();
        let stickers = imp.sticker_widgets.borrow().clone();
        for weak in stickers {
            if let Some(sticker) = weak.upgrade() {
                sticker.pause_animation();
            }
        }
    }

    fn pause_gif_animations_only(&self) {
        self.clear_active_gif_preview();
    }

    fn ensure_active_tab_loaded(&self) {
        let tab = self
            .imp()
            .view_stack
            .borrow()
            .as_ref()
            .and_then(|s| s.visible_child_name())
            .map(|s| s.to_string());

        match tab.as_deref() {
            Some("emoji") => {
                if !self.imp().custom_emoji_loaded.get() {
                    self.load_custom_emoji_packs();
                }
            }
            Some("stickers") => {
                if !self.imp().stickers_loaded.get() {
                    self.load_stickers_tab();
                }
            }
            Some("gifs") => {
                if !self.imp().gifs_loaded.get() {
                    self.load_gifs_tab();
                }
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------------------
    // Tab 1: Emoji (Telegram Server Categories & Custom Emoji Packs — GtkGridView)
    // -------------------------------------------------------------------------

    fn build_emoji_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search Telegram emoji…"))
            .hexpand(true)
            .build();

        let strip_scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let emoji_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        strip_scrolled.set_child(Some(&emoji_strip));

        let title_label = create_section_label(&gettext("Emoji"));
        title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(16)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs GtkListItem");
            let cell = gtk::Box::builder()
                .width_request(38)
                .height_request(38)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();

            let icon = CustomEmojiIcon::with_size(28);
            icon.set_halign(gtk::Align::Center);
            icon.set_valign(gtk::Align::Center);
            icon.set_hexpand(true);
            icon.set_vexpand(true);
            icon.set_visible(false);

            let label = gtk::Label::new(None);
            let attrs = gtk::pango::AttrList::new();
            attrs.insert(gtk::pango::AttrSize::new_size_absolute(20 * gtk::pango::SCALE));
            label.set_attributes(Some(&attrs));
            label.set_halign(gtk::Align::Center);
            label.set_valign(gtk::Align::Center);
            label.set_hexpand(true);
            label.set_vexpand(true);
            label.set_visible(false);

            cell.append(&icon);
            cell.append(&label);
            unsafe {
                cell.set_data("emoji-icon", icon);
                cell.set_data("emoji-label", label);
            }
            list_item.set_child(Some(&cell));
        });

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs GtkListItem");
                let Some(item) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                    return;
                };
                let Some(cell) = list_item.child().and_downcast::<gtk::Box>() else {
                    return;
                };
                let (icon, label) = unsafe {
                    (
                        cell.data::<CustomEmojiIcon>("emoji-icon")
                            .unwrap()
                            .as_ref()
                            .clone(),
                        cell.data::<gtk::Label>("emoji-label")
                            .unwrap()
                            .as_ref()
                            .clone(),
                    )
                };

                let grid_item = item.borrow::<EmojiGridItem>().clone();
                match grid_item {
                    EmojiGridItem::TelegramSticker(sticker) => {
                        if let Some(session) = picker.imp().session.upgrade() {
                            label.set_visible(false);
                            icon.set_visible(true);
                            if !sticker.emoji.is_empty() {
                                cell.set_tooltip_text(Some(&sticker.emoji));
                            } else {
                                cell.set_tooltip_text(None);
                            }
                            icon.set_sticker(sticker, &session);
                        }
                    }
                    EmojiGridItem::StandardEmoji(emoji) => {
                        icon.set_visible(false);
                        icon.clear();
                        label.set_text(&emoji);
                        label.set_visible(true);
                        cell.set_tooltip_text(Some(&emoji));
                    }
                }
            }
        ));

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(6)
            .max_columns(8)
            .single_click_activate(true)
            .build();
        grid.add_css_class("navigation-sidebar");

        grid.connect_activate(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            store,
            move |_, pos| {
                if let Some(item) = store.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                    let grid_item = item.borrow::<EmojiGridItem>().clone();
                    picker.record_recent_emoji(grid_item.clone());
                    match grid_item {
                        EmojiGridItem::TelegramSticker(sticker) => {
                            let custom_id = match &sticker.full_type {
                                tdlib::enums::StickerFullType::CustomEmoji(d) => {
                                    d.custom_emoji_id
                                }
                                _ => sticker.id,
                            };
                            picker.emit_custom_emoji_picked(custom_id, &sticker.emoji);
                        }
                        EmojiGridItem::StandardEmoji(emoji) => {
                            picker.emit_emoji_picked(&emoji);
                        }
                    }
                }
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&grid)
            .build();

        container.append(&search_entry);
        container.append(&strip_scrolled);
        container.append(&title_label);
        container.append(&status_label);
        container.append(&scrolled);

        imp.emoji_search_entry.replace(Some(search_entry.clone()));
        imp.emoji_strip.replace(Some(emoji_strip));
        imp.emoji_title_label.replace(Some(title_label));
        imp.emoji_status_label.replace(Some(status_label));
        imp.emoji_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.on_emoji_search_changed(entry.text().as_str());
            }
        ));

        container.upcast()
    }

    fn record_recent_emoji(&self, item: EmojiGridItem) {
        let mut recent = self.imp().recent_emojis.borrow_mut();
        recent.retain(|existing| match (existing, &item) {
            (EmojiGridItem::TelegramSticker(a), EmojiGridItem::TelegramSticker(b)) => a.id != b.id,
            (EmojiGridItem::StandardEmoji(a), EmojiGridItem::StandardEmoji(b)) => a != b,
            _ => true,
        });
        recent.push_front(item);
        while recent.len() > MAX_RECENT_EMOJIS {
            recent.pop_back();
        }
    }

    fn set_emoji_grid_items(
        &self,
        title: &str,
        set_id: i64,
        items: &[EmojiGridItem],
        remember_as_active: bool,
    ) {
        let imp = self.imp();
        if remember_as_active {
            imp.emoji_active_set_id.set(set_id);
            imp.emoji_active_title.replace(title.to_string());
            imp.emoji_active_items.replace(items.to_vec());
        }
        if let Some(lbl) = imp.emoji_title_label.borrow().clone() {
            lbl.set_label(title);
        }
        if let Some(status) = imp.emoji_status_label.borrow().clone() {
            if items.is_empty() {
                status.set_label(&gettext("No emoji found"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.emoji_store.borrow().clone() {
            let objects: Vec<glib::Object> = items
                .iter()
                .cloned()
                .map(|it| glib::BoxedAnyObject::new(it).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn select_telegram_emoji_category(&self, name: String, emojis: Vec<String>) {
        let imp = self.imp();
        if let Some(entry) = imp.emoji_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        // Show the category's Telegram server emoji list immediately, then enrich with
        // Telegram server Custom Emoji graphics for this category.
        let initial_items: Vec<EmojiGridItem> = emojis
            .iter()
            .cloned()
            .map(EmojiGridItem::StandardEmoji)
            .collect();
        self.set_emoji_grid_items(&name, 0, &initial_items, true);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let query = emojis.join("");
        if query.is_empty() {
            return;
        }
        let gen = imp.emoji_load_gen.get();
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let res = tdlib::functions::search_stickers(
                    tdlib::enums::StickerType::CustomEmoji,
                    query,
                    String::new(),
                    Vec::new(),
                    0,
                    64,
                    client_id,
                )
                .await;
                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }
                if let Ok(tdlib::enums::Stickers::Stickers(data)) = res {
                    if !data.stickers.is_empty()
                        && picker.imp().emoji_active_title.borrow().as_str() == name
                        && picker.imp().emoji_active_set_id.get() == 0
                    {
                        let mut combined: Vec<EmojiGridItem> = data
                            .stickers
                            .into_iter()
                            .map(|s| {
                                CustomEmojiCache::insert_sticker(s.clone());
                                EmojiGridItem::TelegramSticker(s)
                            })
                            .collect();
                        combined.extend(initial_items);
                        picker.set_emoji_grid_items(&name, 0, &combined, true);
                    }
                }
            }
        ));
    }

    fn select_custom_emoji_pack(
        &self,
        set_id: i64,
        title: String,
        covers: Vec<tdlib::types::Sticker>,
    ) {
        let imp = self.imp();
        if let Some(entry) = imp.emoji_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        if let Some(cached) = imp.emoji_pack_cache.borrow().get(&set_id).cloned() {
            let items: Vec<EmojiGridItem> = cached
                .into_iter()
                .map(EmojiGridItem::TelegramSticker)
                .collect();
            self.set_emoji_grid_items(&title, set_id, &items, true);
            return;
        }
        let cover_items: Vec<EmojiGridItem> = covers
            .into_iter()
            .map(|s| {
                CustomEmojiCache::insert_sticker(s.clone());
                EmojiGridItem::TelegramSticker(s)
            })
            .collect();
        self.set_emoji_grid_items(&title, set_id, &cover_items, true);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let gen = imp.emoji_load_gen.get();
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let Ok(tdlib::enums::StickerSet::StickerSet(set)) =
                    tdlib::functions::get_sticker_set(set_id, client_id).await
                else {
                    return;
                };
                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }
                for sticker in &set.stickers {
                    CustomEmojiCache::insert_sticker(sticker.clone());
                }
                picker
                    .imp()
                    .emoji_pack_cache
                    .borrow_mut()
                    .insert(set_id, set.stickers.clone());
                if picker.imp().emoji_active_set_id.get() == set_id {
                    let items: Vec<EmojiGridItem> = set
                        .stickers
                        .into_iter()
                        .map(EmojiGridItem::TelegramSticker)
                        .collect();
                    picker.set_emoji_grid_items(&title, set_id, &items, true);
                }
            }
        ));
    }

    fn emit_emoji_picked(&self, emoji: &str) {
        let cb = self.imp().on_emoji_picked.borrow().clone();
        if let Some(cb) = cb {
            cb(emoji);
        }
    }

    fn emit_custom_emoji_picked(&self, custom_emoji_id: i64, fallback_emoji: &str) {
        let custom_cb = self.imp().on_custom_emoji_picked.borrow().clone();
        if let Some(cb) = custom_cb {
            cb(custom_emoji_id, fallback_emoji);
            return;
        }
        if !fallback_emoji.is_empty() {
            self.emit_emoji_picked(fallback_emoji);
        }
    }

    fn on_emoji_search_changed(&self, raw_query: &str) {
        let imp = self.imp();
        if let Some(id) = imp.emoji_search_timer.take() {
            id.remove();
        }

        let query = raw_query.trim().to_string();
        let gen = imp.emoji_search_gen.get().wrapping_add(1);
        imp.emoji_search_gen.set(gen);

        if query.is_empty() {
            let title = imp.emoji_active_title.borrow().clone();
            let set_id = imp.emoji_active_set_id.get();
            let items = imp.emoji_active_items.borrow().clone();
            self.set_emoji_grid_items(&title, set_id, &items, false);
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(200),
            clone!(
                #[weak(rename_to = picker)]
                self,
                move || {
                    picker.imp().emoji_search_timer.take();
                    picker.run_tdlib_emoji_search(query, gen);
                }
            ),
        );
        imp.emoji_search_timer.replace(Some(timer_id));
    }

    fn run_tdlib_emoji_search(&self, query: String, gen: u64) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let (custom_res, emoji_res) = futures::future::join(
                    tdlib::functions::search_stickers(
                        tdlib::enums::StickerType::CustomEmoji,
                        query.clone(),
                        query.clone(),
                        Vec::new(),
                        0,
                        48,
                        client_id,
                    ),
                    tdlib::functions::search_emojis(query, Vec::new(), client_id),
                )
                .await;

                if picker.imp().emoji_search_gen.get() != gen {
                    return;
                }

                let mut results = Vec::new();
                if let Ok(tdlib::enums::Stickers::Stickers(data)) = custom_res {
                    for s in data.stickers {
                        CustomEmojiCache::insert_sticker(s.clone());
                        results.push(EmojiGridItem::TelegramSticker(s));
                    }
                }
                let mut seen = HashSet::new();
                if let Ok(tdlib::enums::EmojiKeywords::EmojiKeywords(data)) = emoji_res {
                    for kw in data.emoji_keywords.into_iter().take(48) {
                        if seen.insert(kw.emoji.clone()) {
                            results.push(EmojiGridItem::StandardEmoji(kw.emoji));
                        }
                    }
                }
                picker.set_emoji_grid_items(&gettext("Search Results"), 0, &results, false);
            }
        ));
    }

    fn load_custom_emoji_packs(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.custom_emoji_loaded.set(true);
        let gen = imp.emoji_load_gen.get().wrapping_add(1);
        imp.emoji_load_gen.set(gen);
        imp.emoji_pack_cache.borrow_mut().clear();

        let strip = imp.emoji_strip.borrow().clone();
        let Some(strip) = strip else {
            return;
        };

        while let Some(child) = strip.first_child() {
            strip.remove(&child);
        }
        if let Some(store) = imp.emoji_store.borrow().clone() {
            store.remove_all();
        }
        if let Some(status) = imp.emoji_status_label.borrow().clone() {
            status.set_label(&gettext("Loading Telegram emoji…"));
            status.set_visible(true);
        }

        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (cats_res, installed_res, trending_res) = futures::future::join3(
                    tdlib::functions::get_emoji_categories(
                        Some(tdlib::enums::EmojiCategoryType::Default),
                        client_id,
                    ),
                    tdlib::functions::get_installed_sticker_sets(
                        tdlib::enums::StickerType::CustomEmoji,
                        client_id,
                    ),
                    tdlib::functions::get_trending_sticker_sets(
                        tdlib::enums::StickerType::CustomEmoji,
                        0,
                        20,
                        client_id,
                    ),
                )
                .await;

                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }

                // Recent button
                let recent_btn = gtk::Button::builder()
                    .icon_name("document-open-recent-symbolic")
                    .tooltip_text(gettext("Recently Used"))
                    .css_classes(["flat"])
                    .build();
                recent_btn.connect_clicked(clone!(
                    #[weak]
                    picker,
                    move |_| {
                        if let Some(entry) = picker.imp().emoji_search_entry.borrow().clone() {
                            if !entry.text().is_empty() {
                                entry.set_text("");
                            }
                        }
                        let items: Vec<EmojiGridItem> =
                            picker.imp().recent_emojis.borrow().iter().cloned().collect();
                        picker.set_emoji_grid_items(&gettext("Recently Used"), 0, &items, true);
                    }
                ));
                strip.append(&recent_btn);

                let mut selected_initial = false;
                let mut seen_pack_ids = HashSet::new();

                // 1. Official Telegram Server Emoji Categories (with real Telegram server icons)
                if let Ok(tdlib::enums::EmojiCategories::EmojiCategories(cats)) = cats_res {
                    for cat in cats.categories {
                        let emojis = match cat.source {
                            tdlib::enums::EmojiCategorySource::Search(src) => src.emojis,
                            tdlib::enums::EmojiCategorySource::Premium => Vec::new(),
                        };
                        if emojis.is_empty() {
                            continue;
                        }
                        let cat_name = cat.name;
                        let icon = CustomEmojiIcon::with_size(22);
                        icon.set_sticker(cat.icon, &session);
                        let btn = gtk::Button::builder()
                            .child(&icon)
                            .tooltip_text(&cat_name)
                            .css_classes(["flat"])
                            .build();

                        if !selected_initial {
                            selected_initial = true;
                            picker.select_telegram_emoji_category(cat_name.clone(), emojis.clone());
                        }

                        btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.select_telegram_emoji_category(
                                    cat_name.clone(),
                                    emojis.clone(),
                                );
                            }
                        ));
                        strip.append(&btn);
                    }
                }

                // 2. Installed & Trending Telegram Custom Emoji Packs (from Telegram servers)
                let mut packs = Vec::new();
                if let Ok(tdlib::enums::StickerSets::StickerSets(installed)) = installed_res {
                    packs.extend(installed.sets);
                }
                if let Ok(tdlib::enums::TrendingStickerSets::TrendingStickerSets(trending)) =
                    trending_res
                {
                    packs.extend(trending.sets);
                }

                for set_info in packs {
                    if !seen_pack_ids.insert(set_info.id) {
                        continue;
                    }
                    let set_id = set_info.id;
                    let set_title = set_info.title.clone();
                    let covers = set_info.covers;

                    let btn = if let Some(cover) = covers.first() {
                        let icon = CustomEmojiIcon::with_size(22);
                        icon.set_sticker(cover.clone(), &session);
                        gtk::Button::builder()
                            .child(&icon)
                            .tooltip_text(&set_title)
                            .css_classes(["flat"])
                            .build()
                    } else {
                        gtk::Button::builder()
                            .label(
                                set_title
                                    .chars()
                                    .next()
                                    .map(|c| c.to_string())
                                    .unwrap_or_else(|| "E".to_string()),
                            )
                            .tooltip_text(&set_title)
                            .css_classes(["flat"])
                            .build()
                    };

                    if !selected_initial {
                        selected_initial = true;
                        picker.select_custom_emoji_pack(set_id, set_title.clone(), covers.clone());
                    }

                    btn.connect_clicked(clone!(
                        #[weak]
                        picker,
                        move |_| {
                            picker.select_custom_emoji_pack(
                                set_id,
                                set_title.clone(),
                                covers.clone(),
                            );
                        }
                    ));
                    strip.append(&btn);
                }

                if !selected_initial {
                    let recent_items: Vec<EmojiGridItem> =
                        picker.imp().recent_emojis.borrow().iter().cloned().collect();
                    picker.set_emoji_grid_items(&gettext("Emoji"), 0, &recent_items, true);
                }
            }
        ));
    }

    // -------------------------------------------------------------------------
    // Tab 2: Stickers (Virtualized GtkGridView)
    // -------------------------------------------------------------------------

    fn build_stickers_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search stickers…"))
            .hexpand(true)
            .build();

        let strip_scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let pack_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        strip_scrolled.set_child(Some(&pack_strip));

        let header = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        let pack_title = create_section_label(&gettext("Stickers"));
        pack_title.set_hexpand(true);
        pack_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let preview_btn = gtk::Button::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("View Sticker Pack"))
            .css_classes(["flat"])
            .visible(false)
            .build();
        preview_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |btn| {
                let set_id = picker.imp().sticker_active_set_id.get();
                if set_id != 0 {
                    if let Some(session) = picker.imp().session.upgrade() {
                        show_sticker_set_dialog(btn, &session, set_id);
                    }
                }
            }
        ));
        header.append(&pack_title);
        header.append(&preview_btn);

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(16)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs GtkListItem");
            let widget = Sticker::with_size_static(64);
            widget.set_halign(gtk::Align::Center);
            widget.set_valign(gtk::Align::Center);
            widget.set_margin_top(2);
            widget.set_margin_bottom(2);
            widget.set_margin_start(2);
            widget.set_margin_end(2);
            list_item.set_child(Some(&widget));
        });

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs GtkListItem");
                let Some(session) = picker.imp().session.upgrade() else {
                    return;
                };
                let Some(item) = list_item
                    .item()
                    .and_downcast::<glib::BoxedAnyObject>()
                else {
                    return;
                };
                let Some(widget) = list_item.child().and_downcast::<Sticker>() else {
                    return;
                };
                let sticker = item.borrow::<tdlib::types::Sticker>().clone();
                if !sticker.emoji.is_empty() {
                    widget.set_tooltip_text(Some(&sticker.emoji));
                } else {
                    widget.set_tooltip_text(None);
                }
                widget.update_sticker(sticker, false, session);
            }
        ));

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(4)
            .max_columns(5)
            .single_click_activate(true)
            .build();
        grid.add_css_class("navigation-sidebar");

        grid.connect_activate(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            store,
            move |_, pos| {
                if let Some(item) = store.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                    let sticker = item.borrow::<tdlib::types::Sticker>().clone();
                    let cb = picker.imp().on_sticker_picked.borrow().clone();
                    if let Some(cb) = cb {
                        cb(sticker);
                    }
                    picker.popdown();
                }
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&grid)
            .build();

        container.append(&search_entry);
        container.append(&strip_scrolled);
        container.append(&header);
        container.append(&status_label);
        container.append(&scrolled);

        imp.sticker_search_entry.replace(Some(search_entry.clone()));
        imp.sticker_pack_strip.replace(Some(pack_strip));
        imp.sticker_pack_title.replace(Some(pack_title));
        imp.sticker_pack_preview_btn.replace(Some(preview_btn));
        imp.sticker_status_label.replace(Some(status_label));
        imp.sticker_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.on_sticker_search_changed(entry.text().as_str());
            }
        ));

        container.upcast()
    }

    fn set_sticker_grid_items(
        &self,
        title: &str,
        set_id: i64,
        stickers: &[tdlib::types::Sticker],
        remember_as_active: bool,
    ) {
        let imp = self.imp();
        if remember_as_active {
            imp.sticker_active_set_id.set(set_id);
            imp.sticker_active_title.replace(title.to_string());
            imp.sticker_active_items.replace(stickers.to_vec());
        }
        if let Some(lbl) = imp.sticker_pack_title.borrow().clone() {
            lbl.set_label(title);
        }
        if let Some(btn) = imp.sticker_pack_preview_btn.borrow().clone() {
            btn.set_visible(set_id != 0);
        }
        if let Some(status) = imp.sticker_status_label.borrow().clone() {
            if stickers.is_empty() {
                status.set_label(&gettext("No stickers"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.sticker_store.borrow().clone() {
            let objects: Vec<glib::Object> = stickers
                .iter()
                .cloned()
                .map(|s| glib::BoxedAnyObject::new(s).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn select_sticker_pack(&self, set_id: i64, title: String, covers: Vec<tdlib::types::Sticker>) {
        let imp = self.imp();
        if let Some(entry) = imp.sticker_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        if let Some(cached) = imp.sticker_pack_cache.borrow().get(&set_id).cloned() {
            self.set_sticker_grid_items(&title, set_id, &cached, true);
            return;
        }
        self.set_sticker_grid_items(&title, set_id, &covers, true);
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let gen = imp.sticker_load_gen.get();
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let Ok(tdlib::enums::StickerSet::StickerSet(set)) =
                    tdlib::functions::get_sticker_set(set_id, client_id).await
                else {
                    return;
                };
                if picker.imp().sticker_load_gen.get() != gen {
                    return;
                }
                picker
                    .imp()
                    .sticker_pack_cache
                    .borrow_mut()
                    .insert(set_id, set.stickers.clone());
                if picker.imp().sticker_active_set_id.get() == set_id {
                    picker.set_sticker_grid_items(&title, set_id, &set.stickers, true);
                }
            }
        ));
    }

    fn load_stickers_tab(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.stickers_loaded.set(true);
        let gen = imp.sticker_load_gen.get().wrapping_add(1);
        imp.sticker_load_gen.set(gen);
        imp.sticker_pack_cache.borrow_mut().clear();

        let pack_strip = imp.sticker_pack_strip.borrow().clone();
        let Some(pack_strip) = pack_strip else {
            return;
        };

        while let Some(child) = pack_strip.first_child() {
            pack_strip.remove(&child);
        }
        if let Some(store) = imp.sticker_store.borrow().clone() {
            store.remove_all();
        }
        if let Some(status) = imp.sticker_status_label.borrow().clone() {
            status.set_label(&gettext("Loading stickers…"));
            status.set_visible(true);
        }

        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (favorites_res, recent_res, sets_res) = futures::future::join3(
                    tdlib::functions::get_favorite_stickers(client_id),
                    tdlib::functions::get_recent_stickers(false, client_id),
                    tdlib::functions::get_installed_sticker_sets(
                        tdlib::enums::StickerType::Regular,
                        client_id,
                    ),
                )
                .await;

                if picker.imp().sticker_load_gen.get() != gen {
                    return;
                }

                let mut selected_initial = false;

                if let Ok(tdlib::enums::Stickers::Stickers(fav)) = favorites_res {
                    if !fav.stickers.is_empty() {
                        let stickers = fav.stickers;
                        if !selected_initial {
                            selected_initial = true;
                            picker.set_sticker_grid_items(&gettext("Favorites"), 0, &stickers, true);
                        }
                        let jump = gtk::Button::builder()
                            .icon_name("starred-symbolic")
                            .tooltip_text(gettext("Favorites"))
                            .css_classes(["flat"])
                            .build();
                        jump.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                if let Some(entry) =
                                    picker.imp().sticker_search_entry.borrow().clone()
                                {
                                    if !entry.text().is_empty() {
                                        entry.set_text("");
                                    }
                                }
                                picker.set_sticker_grid_items(
                                    &gettext("Favorites"),
                                    0,
                                    &stickers,
                                    true,
                                );
                            }
                        ));
                        pack_strip.append(&jump);
                    }
                }

                if let Ok(tdlib::enums::Stickers::Stickers(recent)) = recent_res {
                    if !recent.stickers.is_empty() {
                        let stickers = recent.stickers;
                        if !selected_initial {
                            selected_initial = true;
                            picker.set_sticker_grid_items(&gettext("Recent"), 0, &stickers, true);
                        }
                        let jump = gtk::Button::builder()
                            .icon_name("document-open-recent-symbolic")
                            .tooltip_text(gettext("Recent"))
                            .css_classes(["flat"])
                            .build();
                        jump.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                if let Some(entry) =
                                    picker.imp().sticker_search_entry.borrow().clone()
                                {
                                    if !entry.text().is_empty() {
                                        entry.set_text("");
                                    }
                                }
                                picker.set_sticker_grid_items(
                                    &gettext("Recent"),
                                    0,
                                    &stickers,
                                    true,
                                );
                            }
                        ));
                        pack_strip.append(&jump);
                    }
                }

                if let Ok(tdlib::enums::StickerSets::StickerSets(sets)) = sets_res {
                    for set_info in sets.sets {
                        let set_id = set_info.id;
                        let set_title = set_info.title.clone();
                        let covers = set_info.covers;

                        let strip_btn = if let Some(cover) = covers.first() {
                            let thumb = Sticker::with_size_static(24);
                            thumb.update_sticker(cover.clone(), false, session.clone());
                            picker.imp().sticker_widgets.borrow_mut().push(thumb.downgrade());
                            gtk::Button::builder()
                                .child(&thumb)
                                .tooltip_text(&set_title)
                                .css_classes(["flat"])
                                .build()
                        } else {
                            gtk::Button::builder()
                                .label(
                                    set_title
                                        .chars()
                                        .next()
                                        .map(|c| c.to_string())
                                        .unwrap_or_else(|| "S".to_string()),
                                )
                                .tooltip_text(&set_title)
                                .css_classes(["flat"])
                                .build()
                        };

                        if !selected_initial {
                            selected_initial = true;
                            picker.select_sticker_pack(set_id, set_title.clone(), covers.clone());
                        }

                        strip_btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.select_sticker_pack(
                                    set_id,
                                    set_title.clone(),
                                    covers.clone(),
                                );
                            }
                        ));
                        pack_strip.append(&strip_btn);
                    }
                }

                if !selected_initial {
                    picker.set_sticker_grid_items(&gettext("Stickers"), 0, &[], true);
                }
            }
        ));
    }

    fn on_sticker_search_changed(&self, raw_query: &str) {
        let imp = self.imp();
        if let Some(id) = imp.sticker_search_timer.take() {
            id.remove();
        }

        let query = raw_query.trim().to_string();
        let gen = imp.sticker_search_gen.get().wrapping_add(1);
        imp.sticker_search_gen.set(gen);

        if query.is_empty() {
            let title = imp.sticker_active_title.borrow().clone();
            let set_id = imp.sticker_active_set_id.get();
            let items = imp.sticker_active_items.borrow().clone();
            self.set_sticker_grid_items(&title, set_id, &items, false);
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(200),
            clone!(
                #[weak(rename_to = picker)]
                self,
                move || {
                    picker.imp().sticker_search_timer.take();
                    picker.run_sticker_search(query, gen);
                }
            ),
        );
        imp.sticker_search_timer.replace(Some(timer_id));
    }

    fn run_sticker_search(&self, query: String, gen: u64) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let res = tdlib::functions::search_stickers(
                    tdlib::enums::StickerType::Regular,
                    query.clone(),
                    query,
                    Vec::new(),
                    0,
                    48,
                    client_id,
                )
                .await;

                if picker.imp().sticker_search_gen.get() != gen {
                    return;
                }

                let Ok(tdlib::enums::Stickers::Stickers(data)) = res else {
                    return;
                };

                picker.set_sticker_grid_items(&gettext("Search Results"), 0, &data.stickers, false);
            }
        ));
    }

    // -------------------------------------------------------------------------
    // Tab 3: GIFs (Virtualized GtkGridView)
    // -------------------------------------------------------------------------

    fn build_gifs_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Filter saved GIFs…"))
            .hexpand(true)
            .build();

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(16)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs GtkListItem");
                let picture = gtk::Picture::builder()
                    .can_shrink(true)
                    .content_fit(gtk::ContentFit::Cover)
                    .width_request(104)
                    .height_request(84)
                    .build();

                let frame = gtk::Box::builder()
                    .overflow(gtk::Overflow::Hidden)
                    .css_classes(["card"])
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .build();
                frame.append(&picture);

                let bound_anim: Rc<RefCell<Option<tdlib::types::Animation>>> =
                    Rc::new(RefCell::new(None));
                let static_tex: Rc<RefCell<Option<gdk::Texture>>> = Rc::new(RefCell::new(None));
                let cell_gen = Rc::new(Cell::new(0u64));

                let motion = gtk::EventControllerMotion::new();
                motion.connect_enter(clone!(
                    #[weak]
                    picker,
                    #[weak]
                    picture,
                    #[strong]
                    bound_anim,
                    #[strong]
                    static_tex,
                    move |_, _, _| {
                        if !crate::application::autoplay_animations() || !picker.is_mapped() {
                            return;
                        }
                        let Some(anim) = bound_anim.borrow().clone() else {
                            return;
                        };
                        let Some(session) = picker.imp().session.upgrade() else {
                            return;
                        };
                        picker.clear_active_gif_preview();
                        let hover_gen = picker.imp().gif_hover_gen.get();

                        if anim.animation.local.is_downloading_completed
                            && !anim.animation.local.path.is_empty()
                        {
                            let media = gtk::MediaFile::for_filename(&anim.animation.local.path);
                            media.set_muted(true);
                            media.set_loop(true);
                            media.play();
                            picture.set_paintable(Some(&media));
                            let fallback = static_tex.borrow().clone();
                            picker.imp().active_gif_preview.replace(Some((
                                media,
                                picture.downgrade(),
                                fallback,
                            )));
                        } else {
                            let anim_file_id = anim.animation.id;
                            utils::spawn(clone!(
                                #[weak]
                                picker,
                                #[weak]
                                session,
                                #[weak]
                                picture,
                                #[strong]
                                static_tex,
                                async move {
                                    if let Ok(file) = session.download_file(anim_file_id).await {
                                        if picker.imp().gif_hover_gen.get() == hover_gen
                                            && picker.is_mapped()
                                            && !file.local.path.is_empty()
                                        {
                                            let media =
                                                gtk::MediaFile::for_filename(&file.local.path);
                                            media.set_muted(true);
                                            media.set_loop(true);
                                            media.play();
                                            picture.set_paintable(Some(&media));
                                            let fallback = static_tex.borrow().clone();
                                            picker.imp().active_gif_preview.replace(Some((
                                                media,
                                                picture.downgrade(),
                                                fallback,
                                            )));
                                        }
                                    }
                                }
                            ));
                        }
                    }
                ));
                motion.connect_leave(clone!(
                    #[weak]
                    picker,
                    move |_| {
                        picker.clear_active_gif_preview();
                    }
                ));
                frame.add_controller(motion);

                unsafe {
                    frame.set_data("gif-picture", picture);
                    frame.set_data("gif-anim", bound_anim);
                    frame.set_data("gif-tex", static_tex);
                    frame.set_data("gif-gen", cell_gen);
                }
                list_item.set_child(Some(&frame));
            }
        ));

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs GtkListItem");
                let Some(session) = picker.imp().session.upgrade() else {
                    return;
                };
                let Some(item) = list_item
                    .item()
                    .and_downcast::<glib::BoxedAnyObject>()
                else {
                    return;
                };
                let Some(frame) = list_item.child().and_downcast::<gtk::Box>() else {
                    return;
                };
                let animation = item.borrow::<tdlib::types::Animation>().clone();

                let (picture, bound_anim, static_tex, cell_gen) = unsafe {
                    (
                        frame.data::<gtk::Picture>("gif-picture").unwrap().as_ref().clone(),
                        frame
                            .data::<Rc<RefCell<Option<tdlib::types::Animation>>>>("gif-anim")
                            .unwrap()
                            .as_ref()
                            .clone(),
                        frame
                            .data::<Rc<RefCell<Option<gdk::Texture>>>>("gif-tex")
                            .unwrap()
                            .as_ref()
                            .clone(),
                        frame
                            .data::<Rc<Cell<u64>>>("gif-gen")
                            .unwrap()
                            .as_ref()
                            .clone(),
                    )
                };

                let gen = cell_gen.get().wrapping_add(1);
                cell_gen.set(gen);
                bound_anim.replace(Some(animation.clone()));
                static_tex.replace(None);

                if !animation.file_name.is_empty() {
                    frame.set_tooltip_text(Some(&animation.file_name));
                } else {
                    frame.set_tooltip_text(None);
                }

                if let Some(ref mini) = animation.minithumbnail {
                    if let Some(tex) = texture_cache::get_or_decode_minithumbnail(&mini.data) {
                        picture.set_paintable(Some(&tex));
                        static_tex.replace(Some(tex));
                    } else {
                        picture.set_paintable(gdk::Paintable::NONE);
                    }
                } else {
                    picture.set_paintable(gdk::Paintable::NONE);
                }

                if let Some(thumb) = animation.thumbnail {
                    if matches!(
                        thumb.format,
                        tdlib::enums::ThumbnailFormat::Jpeg
                            | tdlib::enums::ThumbnailFormat::Webp
                            | tdlib::enums::ThumbnailFormat::Png
                            | tdlib::enums::ThumbnailFormat::Gif
                    ) {
                        if let Some(cached) = texture_cache::get_cached_file(thumb.file.id, 220) {
                            picture.set_paintable(Some(&cached));
                            static_tex.replace(Some(cached));
                        } else {
                            utils::spawn(clone!(
                                #[weak]
                                session,
                                #[weak]
                                picture,
                                #[strong]
                                static_tex,
                                #[strong]
                                cell_gen,
                                async move {
                                    let thumb_path = if thumb.file.local.is_downloading_completed
                                        && !thumb.file.local.path.is_empty()
                                    {
                                        Some(thumb.file.local.path)
                                    } else {
                                        session
                                            .download_file(thumb.file.id)
                                            .await
                                            .ok()
                                            .map(|f| f.local.path)
                                            .filter(|p| !p.is_empty())
                                    };
                                    if let Some(path) = thumb_path {
                                        if let Some(tex) = texture_cache::load_file_texture(
                                            thumb.file.id,
                                            path,
                                            220,
                                        )
                                        .await
                                        {
                                            if cell_gen.get() == gen {
                                                static_tex.replace(Some(tex.clone()));
                                                if picture
                                                    .paintable()
                                                    .and_then(|p| {
                                                        p.downcast::<gtk::MediaFile>().ok()
                                                    })
                                                    .is_none()
                                                {
                                                    picture.set_paintable(Some(&tex));
                                                }
                                            }
                                        }
                                    }
                                }
                            ));
                        }
                    }
                }
            }
        ));

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(2)
            .max_columns(3)
            .single_click_activate(true)
            .build();
        grid.add_css_class("navigation-sidebar");

        grid.connect_activate(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            store,
            move |_, pos| {
                if let Some(item) = store.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                    let animation = item.borrow::<tdlib::types::Animation>().clone();
                    let cb = picker.imp().on_animation_picked.borrow().clone();
                    if let Some(cb) = cb {
                        cb(animation);
                    }
                    picker.popdown();
                }
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&grid)
            .build();

        container.append(&search_entry);
        container.append(&status_label);
        container.append(&scrolled);

        imp.gif_search_entry.replace(Some(search_entry.clone()));
        imp.gif_status_label.replace(Some(status_label));
        imp.gif_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.rebuild_gifs_grid(entry.text().as_str());
            }
        ));

        container.upcast()
    }

    fn load_gifs_tab(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.gifs_loaded.set(true);
        let gen = imp.gif_load_gen.get().wrapping_add(1);
        imp.gif_load_gen.set(gen);

        if let Some(status) = imp.gif_status_label.borrow().clone() {
            status.set_label(&gettext("Loading GIFs…"));
            status.set_visible(true);
        }

        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            async move {
                let res = tdlib::functions::get_saved_animations(client_id).await;
                if picker.imp().gif_load_gen.get() != gen {
                    return;
                }

                match res {
                    Ok(tdlib::enums::Animations::Animations(data)) => {
                        picker.imp().saved_animations.replace(data.animations);
                        let filter = picker
                            .imp()
                            .gif_search_entry
                            .borrow()
                            .as_ref()
                            .map(|e| e.text().to_string())
                            .unwrap_or_default();
                        picker.rebuild_gifs_grid(&filter);
                    }
                    Err(e) => {
                        log::warn!("Failed to load saved animations: {e:?}");
                        if let Some(status) = picker.imp().gif_status_label.borrow().clone() {
                            status.set_label(&gettext("Failed to load GIFs"));
                            status.set_visible(true);
                        }
                    }
                }
            }
        ));
    }

    fn rebuild_gifs_grid(&self, raw_filter: &str) {
        let imp = self.imp();
        let gif_store = imp.gif_store.borrow().clone();
        let status_label = imp.gif_status_label.borrow().clone();
        let Some(gif_store) = gif_store else {
            return;
        };

        self.clear_active_gif_preview();

        let filter = raw_filter.trim().to_lowercase();
        let objects: Vec<glib::Object> = {
            let stored = imp.saved_animations.borrow();
            stored
                .iter()
                .filter(|a| {
                    filter.is_empty()
                        || a.file_name.to_lowercase().contains(&filter)
                        || a.mime_type.to_lowercase().contains(&filter)
                })
                .cloned()
                .map(|a| glib::BoxedAnyObject::new(a).upcast())
                .collect()
        };

        if let Some(status) = status_label {
            if objects.is_empty() {
                status.set_label(&if filter.is_empty() {
                    gettext("No saved GIFs")
                } else {
                    gettext("No matching GIFs")
                });
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }

        gif_store.splice(0, gif_store.n_items(), &objects);
    }
}

fn create_section_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["heading"])
        .margin_start(4)
        .build()
}

fn create_sticker_flowbox() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .max_children_per_line(4)
        .min_children_per_line(4)
        .row_spacing(4)
        .column_spacing(4)
        .valign(gtk::Align::Start)
        .build()
}

/// Opens an `adw::Dialog` previewing a Telegram sticker pack and allowing the user
/// to add or remove the pack via `tdlib::functions::change_sticker_set`.
pub(crate) fn show_sticker_set_dialog(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    set_id: i64,
) {
    if set_id == 0 {
        return;
    }

    let dialog = adw::Dialog::builder()
        .title(gettext("Sticker Pack"))
        .content_width(420)
        .content_height(520)
        .build();

    let toolbar_view = adw::ToolbarView::new();
    let window_title = adw::WindowTitle::new(&gettext("Sticker Pack"), "");
    let header_bar = adw::HeaderBar::builder().title_widget(&window_title).build();
    toolbar_view.add_top_bar(&header_bar);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();

    let body_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();

    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(48)
        .build();

    let status_label = gtk::Label::builder()
        .css_classes(["dim-label"])
        .halign(gtk::Align::Center)
        .margin_top(48)
        .visible(false)
        .build();

    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .max_children_per_line(5)
        .min_children_per_line(4)
        .row_spacing(8)
        .column_spacing(8)
        .valign(gtk::Align::Start)
        .visible(false)
        .build();

    body_box.append(&spinner);
    body_box.append(&status_label);
    body_box.append(&flow);
    scrolled.set_child(Some(&body_box));
    toolbar_view.set_content(Some(&scrolled));

    let action_btn = gtk::Button::builder()
        .label(gettext("Loading…"))
        .sensitive(false)
        .hexpand(true)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    let bottom_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .build();
    bottom_bar.append(&action_btn);
    toolbar_view.add_bottom_bar(&bottom_bar);

    dialog.set_child(Some(&toolbar_view));

    let dialog_stickers: Rc<RefCell<Vec<glib::WeakRef<Sticker>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let is_installed_state: Rc<Cell<bool>> = Rc::new(Cell::new(false));

    dialog.connect_closed(clone!(
        #[strong]
        dialog_stickers,
        move |_| {
            let list = dialog_stickers.borrow().clone();
            for weak in list {
                if let Some(s) = weak.upgrade() {
                    s.pause_animation();
                }
            }
        }
    ));

    let client_id = session.client_().id();

    action_btn.connect_clicked(clone!(
        #[weak]
        session,
        #[weak]
        action_btn,
        #[strong]
        is_installed_state,
        move |_| {
            let target_install = !is_installed_state.get();
            action_btn.set_sensitive(false);
            let cid = session.client_().id();

            utils::spawn(clone!(
                #[weak]
                action_btn,
                #[strong]
                is_installed_state,
                async move {
                    match tdlib::functions::change_sticker_set(
                        set_id,
                        target_install,
                        false,
                        cid,
                    )
                    .await
                    {
                        Ok(()) => {
                            is_installed_state.set(target_install);
                            update_pack_action_button(&action_btn, target_install);
                        }
                        Err(e) => {
                            log::warn!("Failed to update sticker set {set_id}: {e:?}");
                        }
                    }
                    action_btn.set_sensitive(true);
                }
            ));
        }
    ));

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        session,
        #[weak]
        window_title,
        #[weak]
        spinner,
        #[weak]
        status_label,
        #[weak]
        flow,
        #[weak]
        action_btn,
        #[strong]
        dialog_stickers,
        #[strong]
        is_installed_state,
        async move {
            let res = tdlib::functions::get_sticker_set(set_id, client_id).await;
            spinner.set_spinning(false);
            spinner.set_visible(false);

            match res {
                Ok(tdlib::enums::StickerSet::StickerSet(set)) => {
                    dialog.set_title(&set.title);
                    window_title.set_title(&set.title);
                    let count_str = set.stickers.len().to_string();
                    window_title.set_subtitle(&gettext_f(
                        "{count} stickers",
                        &[("count", &count_str)],
                    ));

                    is_installed_state.set(set.is_installed);
                    update_pack_action_button(&action_btn, set.is_installed);
                    action_btn.set_sensitive(true);

                    for sticker in set.stickers {
                        let s = Sticker::with_size_static(68);
                        s.update_sticker(sticker.clone(), false, session.clone());
                        if !sticker.emoji.is_empty() {
                            s.set_tooltip_text(Some(&sticker.emoji));
                        }
                        dialog_stickers.borrow_mut().push(s.downgrade());
                        flow.insert(&s, -1);
                    }
                    flow.set_visible(true);
                }
                Err(e) => {
                    log::warn!("Failed to load sticker set {set_id}: {e:?}");
                    status_label.set_label(&gettext("Failed to load sticker pack"));
                    status_label.set_visible(true);
                }
            }
        }
    ));

    dialog.present(Some(parent.as_ref()));
}

fn update_pack_action_button(button: &gtk::Button, is_installed: bool) {
    button.remove_css_class("suggested-action");
    button.remove_css_class("destructive-action");
    if is_installed {
        button.set_label(&gettext("Remove Stickers"));
        button.add_css_class("destructive-action");
    } else {
        button.set_label(&gettext("Add Stickers"));
        button.add_css_class("suggested-action");
    }
}
