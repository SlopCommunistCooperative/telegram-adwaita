use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::model;

mod cells;
mod emoji_catalog;
mod emoji_tab;
mod gifs_tab;
mod sticker_set_dialog;
mod stickers_tab;

pub(crate) use self::sticker_set_dialog::show_sticker_set_dialog;

type EmojiCallback = Rc<dyn Fn(&str)>;
type CustomEmojiCallback = Rc<dyn Fn(i64, &str)>;
type StickerCallback = Rc<dyn Fn(tdlib::types::Sticker)>;
type AnimationCallback = Rc<dyn Fn(tdlib::types::Animation)>;
type BackspaceCallback = Rc<dyn Fn()>;

const PICKER_WIDTH: i32 = 376;
const PICKER_HEIGHT: i32 = 456;
const MAX_RECENT_EMOJIS: usize = 32;

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub(super) enum EmojiGridItem {
    TelegramSticker(tdlib::types::Sticker),
    StandardEmoji(String),
}

#[derive(Clone)]
pub(super) enum EmojiListRowData {
    Header {
        title: String,
        is_premium_locked: bool,
    },
    Items(Vec<EmojiGridItem>),
}

#[derive(Clone)]
pub(super) enum StickerListRowData {
    Header { title: String, set_id: i64 },
    Items(Vec<tdlib::types::Sticker>),
}

pub(super) struct GifPreviewHandle {
    pub(super) media: crate::ui::PlayerStream,
    pub(super) cell: glib::WeakRef<cells::GifGridCell>,
    pub(super) prepared_handler: Option<glib::SignalHandlerId>,
    pub(super) error_handler: Option<glib::SignalHandlerId>,
}

#[derive(Clone)]
pub(super) struct StripEntry {
    pub(super) id: String,
    pub(super) button: gtk::Button,
    pub(super) outline_icon: Option<&'static str>,
    pub(super) filled_icon: Option<&'static str>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct EmojiStickerPicker {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,

        pub(super) view_stack: RefCell<Option<adw::ViewStack>>,
        pub(super) emoji_tab_btn: RefCell<Option<gtk::Button>>,
        pub(super) stickers_tab_btn: RefCell<Option<gtk::Button>>,
        pub(super) gifs_tab_btn: RefCell<Option<gtk::Button>>,
        pub(super) backspace_btn: RefCell<Option<gtk::Button>>,

        // Callbacks
        pub(super) on_emoji_picked: RefCell<Option<EmojiCallback>>,
        pub(super) on_custom_emoji_picked: RefCell<Option<CustomEmojiCallback>>,
        pub(super) on_sticker_picked: RefCell<Option<StickerCallback>>,
        pub(super) on_animation_picked: RefCell<Option<AnimationCallback>>,
        pub(super) on_backspace: RefCell<Option<BackspaceCallback>>,

        // Emoji tab (sectioned virtualized GtkListView + Telegram mood filters + installed packs)
        pub(super) emoji_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) emoji_mood_bar: RefCell<Option<gtk::Box>>,
        pub(super) emoji_active_mood: RefCell<Option<String>>,
        pub(super) emoji_strip: RefCell<Option<gtk::Box>>,
        pub(super) emoji_strip_entries: RefCell<Vec<StripEntry>>,
        pub(super) emoji_section_positions: RefCell<HashMap<String, u32>>,
        pub(super) emoji_list_view: RefCell<Option<gtk::ListView>>,
        pub(super) emoji_status_label: RefCell<Option<gtk::Label>>,
        pub(super) emoji_store: RefCell<Option<gtk::gio::ListStore>>,
        pub(super) emoji_installed_sets: RefCell<Vec<tdlib::types::StickerSetInfo>>,
        pub(super) emoji_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) recent_emojis: RefCell<VecDeque<EmojiGridItem>>,
        pub(super) custom_emoji_loaded: Cell<bool>,
        pub(super) emoji_load_gen: Cell<u64>,
        pub(super) emoji_search_gen: Cell<u64>,
        pub(super) emoji_search_timer: RefCell<Option<glib::SourceId>>,

        // Stickers tab (sectioned virtualized GtkListView + Telegram mood filters + no overlapping scrollbar)
        pub(super) sticker_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) sticker_mood_bar: RefCell<Option<gtk::Box>>,
        pub(super) sticker_active_mood: RefCell<Option<String>>,
        pub(super) sticker_pack_strip: RefCell<Option<gtk::Box>>,
        pub(super) sticker_strip_entries: RefCell<Vec<StripEntry>>,
        pub(super) sticker_section_positions: RefCell<HashMap<String, u32>>,
        pub(super) sticker_list_view: RefCell<Option<gtk::ListView>>,
        pub(super) sticker_status_label: RefCell<Option<gtk::Label>>,
        pub(super) sticker_store: RefCell<Option<gtk::gio::ListStore>>,
        pub(super) sticker_favorites: RefCell<Vec<tdlib::types::Sticker>>,
        pub(super) sticker_recents: RefCell<Vec<tdlib::types::Sticker>>,
        pub(super) sticker_installed_sets: RefCell<Vec<tdlib::types::StickerSetInfo>>,
        pub(super) sticker_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) stickers_loaded: Cell<bool>,
        pub(super) sticker_load_gen: Cell<u64>,
        pub(super) sticker_search_gen: Cell<u64>,
        pub(super) sticker_search_timer: RefCell<Option<glib::SourceId>>,
        pub(super) sticker_widgets:
            RefCell<Vec<glib::WeakRef<crate::ui::components::sticker::Sticker>>>,

        // GIFs tab (virtualized GtkGridView — only ~12 visible cells exist at once)
        pub(super) gif_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) gif_store: RefCell<Option<gtk::gio::ListStore>>,
        pub(super) gif_status_label: RefCell<Option<gtk::Label>>,
        pub(super) saved_animations: RefCell<Vec<tdlib::types::Animation>>,
        pub(super) gifs_loaded: Cell<bool>,
        pub(super) gif_load_gen: Cell<u64>,
        /// At most ONE active hover-preview `PlayerStream` in the entire GIF picker (prevents FD exhaustion).
        pub(super) active_gif_preview: RefCell<Option<GifPreviewHandle>>,
        pub(super) gif_hover_gen: Cell<u64>,
        pub(super) gif_hover_abort: RefCell<Option<futures::future::AbortHandle>>,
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
            obj.add_css_class("picker-popover");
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
    /// Unified Telegram-style Emoji, Sticker, and GIF picker popover.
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

    #[cfg(feature = "showcase")]
    pub(crate) fn select_tab(&self, name: &str) {
        if let Some(stack) = self.imp().view_stack.borrow().as_ref() {
            stack.set_visible_child_name(name);
        }
    }

    pub(crate) fn set_session(&self, session: Option<&model::ClientStateSession>) {
        let imp = self.imp();
        let current = imp.session.upgrade();
        if current.as_ref() == session {
            return;
        }
        imp.session.set(session);
        imp.emoji_pack_cache.borrow_mut().clear();
        imp.emoji_installed_sets.borrow_mut().clear();
        imp.sticker_pack_cache.borrow_mut().clear();
        imp.sticker_installed_sets.borrow_mut().clear();
        imp.sticker_favorites.borrow_mut().clear();
        imp.sticker_recents.borrow_mut().clear();
        imp.recent_emojis.borrow_mut().clear();
        imp.saved_animations.borrow_mut().clear();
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

    pub(crate) fn connect_backspace<F: Fn() + 'static>(&self, callback: F) {
        self.imp().on_backspace.replace(Some(Rc::new(callback)));
    }

    pub(crate) fn pause_animations(&self) {
        self.pause_sticker_animations_only();
        self.clear_active_gif_preview();
    }

    fn build_ui(&self) {
        let imp = self.imp();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .width_request(PICKER_WIDTH)
            .height_request(PICKER_HEIGHT)
            .build();

        let stack = adw::ViewStack::new();
        stack.set_vexpand(true);

        let emoji_page = self.build_emoji_tab();
        let stickers_page = self.build_stickers_tab();
        let gifs_page = self.build_gifs_tab();

        stack.add_named(&emoji_page, Some("emoji"));
        stack.add_named(&stickers_page, Some("stickers"));
        stack.add_named(&gifs_page, Some("gifs"));

        // Telegram-style bottom icon tab bar (Emoji | Stickers | GIFs + Backspace)
        let bottom_bar = gtk::CenterBox::builder()
            .css_classes(["picker-bottom-bar"])
            .build();

        let tabs_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(16)
            .halign(gtk::Align::Center)
            .build();

        let emoji_btn = make_bottom_tab_button("tg-emoji-filled-symbolic", &gettext("Emoji"));
        let stickers_btn = make_bottom_tab_button("tg-sticker-symbolic", &gettext("Stickers"));
        let gifs_btn = make_bottom_tab_button("tg-gif-symbolic", &gettext("GIFs"));

        emoji_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| picker.set_active_tab("emoji")
        ));
        stickers_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| picker.set_active_tab("stickers")
        ));
        gifs_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| picker.set_active_tab("gifs")
        ));

        tabs_box.append(&emoji_btn);
        tabs_box.append(&stickers_btn);
        tabs_box.append(&gifs_btn);

        let backspace_btn = gtk::Button::builder()
            .icon_name("tg-backspace-symbolic")
            .tooltip_text(gettext("Backspace"))
            .focus_on_click(false)
            .css_classes(["flat", "circular", "picker-bottom-tab"])
            .build();
        backspace_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| {
                if let Some(cb) = picker.imp().on_backspace.borrow().clone() {
                    cb();
                }
            }
        ));

        bottom_bar.set_center_widget(Some(&tabs_box));
        bottom_bar.set_end_widget(Some(&backspace_btn));

        imp.emoji_tab_btn.replace(Some(emoji_btn));
        imp.stickers_tab_btn.replace(Some(stickers_btn));
        imp.gifs_tab_btn.replace(Some(gifs_btn));
        imp.backspace_btn.replace(Some(backspace_btn));

        stack.connect_visible_child_name_notify(clone!(
            #[weak(rename_to = picker)]
            self,
            move |stack| {
                let name = stack.visible_child_name();
                let name_str = name.as_deref().unwrap_or("emoji");
                picker.sync_bottom_tab_icons(name_str);
                if name_str != "stickers" {
                    picker.pause_sticker_animations_only();
                }
                if name_str != "gifs" {
                    picker.pause_gif_animations_only();
                }
                picker.ensure_active_tab_loaded();
            }
        ));

        let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
        root.append(&stack);
        root.append(&sep);
        root.append(&bottom_bar);

        imp.view_stack.replace(Some(stack));
        self.sync_bottom_tab_icons("emoji");
        self.set_child(Some(&root));
    }

    fn sync_bottom_tab_icons(&self, active_tab: &str) {
        let imp = self.imp();
        let update_btn = |slot: &RefCell<Option<gtk::Button>>,
                          active: bool,
                          outline: &str,
                          filled: &str| {
            if let Some(btn) = slot.borrow().as_ref() {
                btn.set_icon_name(if active { filled } else { outline });
                if active {
                    btn.add_css_class("active");
                } else {
                    btn.remove_css_class("active");
                }
            }
        };

        update_btn(
            &imp.emoji_tab_btn,
            active_tab == "emoji",
            "tg-emoji-symbolic",
            "tg-emoji-filled-symbolic",
        );
        update_btn(
            &imp.stickers_tab_btn,
            active_tab == "stickers",
            "tg-sticker-symbolic",
            "tg-sticker-filled-symbolic",
        );
        update_btn(
            &imp.gifs_tab_btn,
            active_tab == "gifs",
            "tg-gif-symbolic",
            "tg-gif-filled-symbolic",
        );
        if let Some(bs) = imp.backspace_btn.borrow().as_ref() {
            bs.set_visible(active_tab == "emoji");
        }
    }

    pub(super) fn set_active_strip_entry(entries: &[StripEntry], active_id: &str) {
        for entry in entries {
            let is_active = entry.id == active_id;
            if is_active {
                entry.button.add_css_class("active");
            } else {
                entry.button.remove_css_class("active");
            }
            if let (Some(outline), Some(filled)) = (entry.outline_icon, entry.filled_icon) {
                entry
                    .button
                    .set_icon_name(if is_active { filled } else { outline });
            }
        }
    }

    fn pause_sticker_animations_only(&self) {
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
            Some("gifs") if !self.imp().gifs_loaded.get() => {
                self.load_gifs_tab();
            }
            _ => {}
        }
    }
}

fn make_bottom_tab_button(icon_name: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon_name)
        .tooltip_text(tooltip)
        .focus_on_click(false)
        .css_classes(["flat", "circular", "picker-bottom-tab"])
        .build()
}
