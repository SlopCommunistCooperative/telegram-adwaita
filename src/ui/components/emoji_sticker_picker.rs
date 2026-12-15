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
mod emoji_tab;
mod gifs_tab;
mod sticker_set_dialog;
mod stickers_tab;

pub(crate) use self::sticker_set_dialog::show_sticker_set_dialog;

type EmojiCallback = Rc<dyn Fn(&str)>;
type CustomEmojiCallback = Rc<dyn Fn(i64, &str)>;
type StickerCallback = Rc<dyn Fn(tdlib::types::Sticker)>;
type AnimationCallback = Rc<dyn Fn(tdlib::types::Animation)>;

const PICKER_WIDTH: i32 = 368;
const PICKER_HEIGHT: i32 = 440;
const MAX_RECENT_EMOJIS: usize = 32;

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub(super) enum EmojiGridItem {
    TelegramSticker(tdlib::types::Sticker),
    StandardEmoji(String),
}

pub(super) struct GifPreviewHandle {
    pub(super) media: crate::ui::PlayerStream,
    pub(super) cell: glib::WeakRef<cells::GifGridCell>,
    pub(super) prepared_handler: Option<glib::SignalHandlerId>,
    pub(super) error_handler: Option<glib::SignalHandlerId>,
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
        pub(super) emoji_store: RefCell<Option<gtk::gio::ListStore>>,
        pub(super) emoji_active_title: RefCell<String>,
        pub(super) emoji_active_items: RefCell<Vec<EmojiGridItem>>,
        pub(super) emoji_active_set_id: Cell<i64>,
        pub(super) emoji_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) recent_emojis: RefCell<VecDeque<EmojiGridItem>>,
        pub(super) custom_emoji_loaded: Cell<bool>,
        pub(super) emoji_load_gen: Cell<u64>,
        pub(super) emoji_search_gen: Cell<u64>,
        pub(super) emoji_search_timer: RefCell<Option<glib::SourceId>>,

        // Stickers tab (virtualized GtkGridView — only ~20 visible cells exist at once)
        pub(super) sticker_search_entry: RefCell<Option<gtk::SearchEntry>>,
        pub(super) sticker_pack_strip: RefCell<Option<gtk::Box>>,
        pub(super) sticker_pack_title: RefCell<Option<gtk::Label>>,
        pub(super) sticker_pack_preview_btn: RefCell<Option<gtk::Button>>,
        pub(super) sticker_status_label: RefCell<Option<gtk::Label>>,
        pub(super) sticker_store: RefCell<Option<gtk::gio::ListStore>>,
        pub(super) sticker_active_set_id: Cell<i64>,
        pub(super) sticker_active_title: RefCell<String>,
        pub(super) sticker_active_items: RefCell<Vec<tdlib::types::Sticker>>,
        pub(super) sticker_pack_cache: RefCell<HashMap<i64, Vec<tdlib::types::Sticker>>>,
        pub(super) stickers_loaded: Cell<bool>,
        pub(super) sticker_load_gen: Cell<u64>,
        pub(super) sticker_search_gen: Cell<u64>,
        pub(super) sticker_search_timer: RefCell<Option<glib::SourceId>>,
        pub(super) sticker_widgets: RefCell<Vec<glib::WeakRef<crate::ui::components::sticker::Sticker>>>,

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
        imp.emoji_pack_cache.borrow_mut().clear();
        imp.sticker_pack_cache.borrow_mut().clear();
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

    #[allow(dead_code)]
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
        self.pause_sticker_animations_only();
        self.clear_active_gif_preview();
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

pub(super) fn create_section_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["heading"])
        .margin_start(4)
        .build()
}
