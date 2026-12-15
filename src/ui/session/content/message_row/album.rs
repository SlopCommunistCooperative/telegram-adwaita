use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const TILE_BASE_MAX_SIZE: u32 = 320;
const ALBUM_MAX_TILES: usize = 10;
const GRID_SPACING: i32 = 2;

/// Grid cell placement in a 6-column homogeneous `gtk::Grid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TilePlacement {
    pub(crate) col: i32,
    pub(crate) row: i32,
    pub(crate) col_span: i32,
    pub(crate) row_span: i32,
    pub(crate) width_request: i32,
    pub(crate) height_request: i32,
}

impl TilePlacement {
    const fn new(
        col: i32,
        row: i32,
        col_span: i32,
        row_span: i32,
        width_request: i32,
        height_request: i32,
    ) -> Self {
        Self {
            col,
            row,
            col_span,
            row_span,
            width_request,
            height_request,
        }
    }
}

/// Computes a responsive Telegram-style collage grid layout (on a 6-column grid)
/// for 1–10 album items, adapting to aspect ratios for 2-item and 3-item layouts.
pub(crate) fn compute_album_layout(count: usize, aspects: &[f64]) -> Vec<TilePlacement> {
    let n = count.min(ALBUM_MAX_TILES);
    let aspect_at = |i: usize| aspects.get(i).copied().unwrap_or(1.0);

    match n {
        0 => Vec::new(),
        1 => vec![TilePlacement::new(0, 0, 6, 1, 340, 240)],
        2 => {
            if aspect_at(0) > 1.4 && aspect_at(1) > 1.4 {
                // Two wide landscapes stack nicely vertically.
                vec![
                    TilePlacement::new(0, 0, 6, 1, 340, 155),
                    TilePlacement::new(0, 1, 6, 1, 340, 155),
                ]
            } else {
                // Standard side-by-side 2-up layout.
                vec![
                    TilePlacement::new(0, 0, 3, 1, 170, 210),
                    TilePlacement::new(3, 0, 3, 1, 170, 210),
                ]
            }
        }
        3 => {
            if aspect_at(0) < 0.85 {
                // Portrait hero on the left spanning two rows, 2 stacked tiles on the right.
                vec![
                    TilePlacement::new(0, 0, 4, 2, 224, 262),
                    TilePlacement::new(4, 0, 2, 1, 114, 130),
                    TilePlacement::new(4, 1, 2, 1, 114, 130),
                ]
            } else {
                // Landscape/square hero across top, 2 equal tiles below.
                vec![
                    TilePlacement::new(0, 0, 6, 1, 340, 190),
                    TilePlacement::new(0, 1, 3, 1, 170, 135),
                    TilePlacement::new(3, 1, 3, 1, 170, 135),
                ]
            }
        }
        4 => vec![
            TilePlacement::new(0, 0, 3, 1, 170, 145),
            TilePlacement::new(3, 0, 3, 1, 170, 145),
            TilePlacement::new(0, 1, 3, 1, 170, 145),
            TilePlacement::new(3, 1, 3, 1, 170, 145),
        ],
        5 => vec![
            TilePlacement::new(0, 0, 3, 1, 170, 160),
            TilePlacement::new(3, 0, 3, 1, 170, 160),
            TilePlacement::new(0, 1, 2, 1, 112, 115),
            TilePlacement::new(2, 1, 2, 1, 112, 115),
            TilePlacement::new(4, 1, 2, 1, 112, 115),
        ],
        6 => vec![
            TilePlacement::new(0, 0, 2, 1, 112, 125),
            TilePlacement::new(2, 0, 2, 1, 112, 125),
            TilePlacement::new(4, 0, 2, 1, 112, 125),
            TilePlacement::new(0, 1, 2, 1, 112, 125),
            TilePlacement::new(2, 1, 2, 1, 112, 125),
            TilePlacement::new(4, 1, 2, 1, 112, 125),
        ],
        7 => vec![
            TilePlacement::new(0, 0, 6, 1, 340, 165),
            TilePlacement::new(0, 1, 2, 1, 112, 110),
            TilePlacement::new(2, 1, 2, 1, 112, 110),
            TilePlacement::new(4, 1, 2, 1, 112, 110),
            TilePlacement::new(0, 2, 2, 1, 112, 110),
            TilePlacement::new(2, 2, 2, 1, 112, 110),
            TilePlacement::new(4, 2, 2, 1, 112, 110),
        ],
        8 => vec![
            TilePlacement::new(0, 0, 3, 1, 170, 140),
            TilePlacement::new(3, 0, 3, 1, 170, 140),
            TilePlacement::new(0, 1, 2, 1, 112, 110),
            TilePlacement::new(2, 1, 2, 1, 112, 110),
            TilePlacement::new(4, 1, 2, 1, 112, 110),
            TilePlacement::new(0, 2, 2, 1, 112, 110),
            TilePlacement::new(2, 2, 2, 1, 112, 110),
            TilePlacement::new(4, 2, 2, 1, 112, 110),
        ],
        9 => vec![
            TilePlacement::new(0, 0, 2, 1, 112, 112),
            TilePlacement::new(2, 0, 2, 1, 112, 112),
            TilePlacement::new(4, 0, 2, 1, 112, 112),
            TilePlacement::new(0, 1, 2, 1, 112, 112),
            TilePlacement::new(2, 1, 2, 1, 112, 112),
            TilePlacement::new(4, 1, 2, 1, 112, 112),
            TilePlacement::new(0, 2, 2, 1, 112, 112),
            TilePlacement::new(2, 2, 2, 1, 112, 112),
            TilePlacement::new(4, 2, 2, 1, 112, 112),
        ],
        _ => vec![
            // 10 items: 2 + 3 + 3 + 2 balanced layout
            TilePlacement::new(0, 0, 3, 1, 170, 130),
            TilePlacement::new(3, 0, 3, 1, 170, 130),
            TilePlacement::new(0, 1, 2, 1, 112, 102),
            TilePlacement::new(2, 1, 2, 1, 112, 102),
            TilePlacement::new(4, 1, 2, 1, 112, 102),
            TilePlacement::new(0, 2, 2, 1, 112, 102),
            TilePlacement::new(2, 2, 2, 1, 112, 102),
            TilePlacement::new(4, 2, 2, 1, 112, 102),
            TilePlacement::new(0, 3, 3, 1, 170, 130),
            TilePlacement::new(3, 3, 3, 1, 170, 130),
        ],
    }
}

pub(crate) fn format_video_duration(seconds: i32) -> String {
    let total = seconds.max(0);
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

struct TileMediaMeta {
    aspect_ratio: f64,
    file: Option<tdlib::types::File>,
    minithumbnail: Option<String>,
    video_duration: Option<i32>,
}

fn extract_tile_meta(message: &model::Message, scale_factor: i32) -> TileMediaMeta {
    message.with_content(|content| match content {
        tdlib::enums::MessageContent::MessagePhoto(data) => {
            let target_type = if scale_factor > 1 { "x" } else { "m" };
            let photo_size = data
                .photo
                .sizes
                .iter()
                .find(|s| s.r#type == target_type)
                .or_else(|| data.photo.sizes.last());

            let (aspect_ratio, file) = match photo_size {
                Some(ps) => {
                    let ratio = if ps.height > 0 && ps.width > 0 {
                        ps.width as f64 / ps.height as f64
                    } else {
                        1.0
                    };
                    (ratio, Some(ps.photo.clone()))
                }
                None => (1.0, None),
            };

            TileMediaMeta {
                aspect_ratio,
                file,
                minithumbnail: data.photo.minithumbnail.as_ref().map(|m| m.data.clone()),
                video_duration: None,
            }
        }
        tdlib::enums::MessageContent::MessageVideo(data) => {
            let aspect_ratio = if data.video.height > 0 && data.video.width > 0 {
                data.video.width as f64 / data.video.height as f64
            } else {
                1.0
            };

            let thumb_file = data
                .video
                .thumbnail
                .as_ref()
                .filter(|t| {
                    matches!(
                        t.format,
                        tdlib::enums::ThumbnailFormat::Jpeg
                            | tdlib::enums::ThumbnailFormat::Png
                            | tdlib::enums::ThumbnailFormat::Webp
                    )
                })
                .map(|t| t.file.clone())
                .or_else(|| {
                    data.cover
                        .as_ref()
                        .and_then(|photo| photo.sizes.last().map(|ps| ps.photo.clone()))
                });

            TileMediaMeta {
                aspect_ratio,
                file: thumb_file,
                minithumbnail: data.video.minithumbnail.as_ref().map(|m| m.data.clone()),
                video_duration: Some(data.video.duration),
            }
        }
        _ => TileMediaMeta {
            aspect_ratio: 1.0,
            file: None,
            minithumbnail: None,
            video_duration: None,
        },
    })
}

fn extract_shared_caption(messages: &[model::Message]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for msg in messages {
        let markup = msg.formatted_markup();
        if !markup.is_empty() {
            parts.push(markup);
        }
    }
    parts.join("\n")
}

#[derive(Debug)]
struct AlbumTile {
    overlay: gtk::Overlay,
    picture: gtk::Picture,
    duration_label: gtk::Label,
    play_icon: gtk::Image,
    bound_message: Rc<RefCell<Option<glib::WeakRef<model::Message>>>>,
    attached_placement: Cell<Option<TilePlacement>>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageAlbum {
        pub(super) item: RefCell<Option<model::ChatHistoryItem>>,
        pub(super) messages: RefCell<Vec<model::Message>>,
        pub(super) content_handlers:
            RefCell<Vec<(glib::WeakRef<model::Message>, glib::SignalHandlerId)>>,
        pub(super) load_generation: Cell<u64>,
        pub(super) load_timer: RefCell<Option<glib::SourceId>>,
        pub(super) message_bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) grid: RefCell<Option<gtk::Grid>>,
        pub(super) tile_pool: RefCell<Vec<AlbumTile>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageAlbum {
        const NAME: &'static str = "PaplMessageAlbum";
        type Type = super::MessageAlbum;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("messagealbum");
        }
    }

    impl ObjectImpl for MessageAlbum {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ChatHistoryItem>("message")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "message" => {
                    let item: model::ChatHistoryItem = value.get().unwrap();
                    obj.set_message(&item);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.item.borrow().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();

            let obj = self.obj();
            obj.connect_scale_factor_notify(|obj| {
                let messages = obj.imp().messages.borrow().clone();
                if !messages.is_empty() {
                    obj.rebuild_tiles(&messages);
                }
            });
        }

        fn dispose(&self) {
            self.obj().unbind();
            self.tile_pool.borrow_mut().clear();
            if let Some(bubble) = self.message_bubble.take() {
                bubble.unparent();
            }
            self.grid.replace(None);
        }
    }

    impl WidgetImpl for MessageAlbum {}
    impl ui::MessageBaseImpl for MessageAlbum {}
}

glib::wrapper! {
    pub(crate) struct MessageAlbum(ObjectSubclass<imp::MessageAlbum>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageAlbum {
    type Message = model::ChatHistoryItem;

    fn set_message(&self, item: &Self::Message) {
        self.update_message(item);
    }
}

impl MessageAlbum {
    fn build_ui(&self) {
        let imp = self.imp();

        let bubble = glib::Object::new::<ui::MessageBubble>();
        bubble.add_css_class("media");
        bubble.set_parent(self);

        let grid = gtk::Grid::builder()
            .column_spacing(GRID_SPACING)
            .row_spacing(GRID_SPACING)
            .column_homogeneous(true)
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .build();
        grid.add_css_class("card");
        grid.add_css_class("album-grid");

        bubble.set_prefix(Some(grid.upcast_ref::<gtk::Widget>()));

        imp.grid.replace(Some(grid));
        imp.message_bubble.replace(Some(bubble));
    }

    fn target_max_size(&self) -> u32 {
        TILE_BASE_MAX_SIZE * (self.scale_factor().clamp(1, 3) as u32)
    }

    /// Updates this widget from a `ChatHistoryItem` (expected to contain `ChatHistoryItemType::Album`).
    pub(crate) fn update_message(&self, item: &model::ChatHistoryItem) {
        let imp = self.imp();
        if imp.item.borrow().as_ref() == Some(item) {
            return;
        }

        let Some(messages) = item.album_messages() else {
            self.unbind();
            return;
        };

        imp.item.replace(Some(item.clone()));
        self.update_messages(messages);
        self.notify("message");
    }

    /// Binds a slice of album messages (2–10 photos/videos), disconnecting previous handlers
    /// and invalidating any in-flight async texture downloads from prior recycled items.
    pub(crate) fn update_messages(&self, messages: &[model::Message]) {
        if messages.is_empty() {
            self.unbind();
            return;
        }

        let imp = self.imp();
        let same_ids = {
            let current = imp.messages.borrow();
            current.len() == messages.len()
                && current
                    .iter()
                    .zip(messages.iter())
                    .all(|(a, b)| a.id() == b.id())
        };

        if same_ids {
            self.update_caption(messages);
            return;
        }

        self.disconnect_handlers();
        imp.messages.replace(messages.to_vec());

        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            // Use the first message for sender/reply/reactions and shared bubble metadata.
            bubble.update_from_message(&messages[0], false);
        }
        self.update_caption(messages);
        self.rebuild_tiles(messages);

        let mut handlers = imp.content_handlers.borrow_mut();
        for msg in messages {
            let handler_id = msg.connect_content_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let current = obj.imp().messages.borrow().clone();
                    if !current.is_empty() {
                        obj.update_caption(&current);
                        obj.rebuild_tiles(&current);
                    }
                }
            ));
            let weak_msg = glib::WeakRef::new();
            weak_msg.set(Some(msg));
            handlers.push((weak_msg, handler_id));
        }
    }

    /// Disconnects all per-message signal handlers, cancels in-flight async loads,
    /// and hides pooled collage tiles cleanly for zero-churn widget recycling.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        self.disconnect_handlers();
        if let Some(id) = imp.load_timer.take() {
            id.remove();
        }
        imp.load_generation
            .set(imp.load_generation.get().wrapping_add(1));
        imp.item.replace(None);
        imp.messages.borrow_mut().clear();

        for tile in imp.tile_pool.borrow().iter() {
            tile.bound_message.replace(None);
            tile.picture.set_paintable(gdk::Paintable::NONE);
            if tile.overlay.is_visible() {
                tile.overlay.set_visible(false);
            }
        }
        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    fn disconnect_handlers(&self) {
        for (weak_msg, handler_id) in self.imp().content_handlers.borrow_mut().drain(..) {
            if let Some(msg) = weak_msg.upgrade() {
                msg.disconnect(handler_id);
            }
        }
    }

    fn update_caption(&self, messages: &[model::Message]) {
        if let Some(bubble) = self.imp().message_bubble.borrow().as_ref() {
            bubble.set_label(extract_shared_caption(messages));
        }
    }

    fn rebuild_tiles(&self, messages: &[model::Message]) {
        let imp = self.imp();
        let Some(grid) = imp.grid.borrow().clone() else {
            return;
        };

        if let Some(id) = imp.load_timer.take() {
            id.remove();
        }

        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let scale = self.scale_factor();
        let max_size = self.target_max_size();
        let visible_messages = &messages[..messages.len().min(ALBUM_MAX_TILES)];

        let metas: Vec<TileMediaMeta> = visible_messages
            .iter()
            .map(|m| extract_tile_meta(m, scale))
            .collect();
        let aspects: Vec<f64> = metas.iter().map(|m| m.aspect_ratio).collect();
        let layout = compute_album_layout(visible_messages.len(), &aspects);

        // Ensure pool has enough reusable tiles without recreating widgets during scroll.
        {
            let mut pool = imp.tile_pool.borrow_mut();
            while pool.len() < layout.len() {
                pool.push(self.create_pooled_tile());
            }
        }

        // Detach any pooled tiles beyond `layout.len()` so Grid only measures active tiles.
        let mut deferred_loads: Vec<(model::Message, TileMediaMeta, gtk::Picture)> = Vec::new();
        {
            let pool = imp.tile_pool.borrow();
            for (idx, tile) in pool.iter().enumerate() {
                if idx >= layout.len() {
                    tile.bound_message.replace(None);
                    tile.picture.set_paintable(gdk::Paintable::NONE);
                    if tile.attached_placement.take().is_some() {
                        grid.remove(&tile.overlay);
                    }
                    if tile.overlay.is_visible() {
                        tile.overlay.set_visible(false);
                    }
                }
            }

            for (((tile, message), meta), placement) in pool
                .iter()
                .zip(visible_messages.iter())
                .zip(metas)
                .zip(layout)
            {
                let weak_msg = glib::WeakRef::new();
                weak_msg.set(Some(message));
                tile.bound_message.replace(Some(weak_msg));

                if tile.attached_placement.get() != Some(placement) {
                    if tile.attached_placement.get().is_some() {
                        grid.remove(&tile.overlay);
                    }
                    tile.overlay
                        .set_size_request(placement.width_request, placement.height_request);
                    grid.attach(
                        &tile.overlay,
                        placement.col,
                        placement.row,
                        placement.col_span,
                        placement.row_span,
                    );
                    tile.attached_placement.set(Some(placement));
                }

                if let Some(duration) = meta.video_duration {
                    tile.duration_label.set_label(&format_video_duration(duration));
                    if !tile.duration_label.is_visible() {
                        tile.duration_label.set_visible(true);
                    }
                    if !tile.play_icon.is_visible() {
                        tile.play_icon.set_visible(true);
                    }
                } else {
                    if tile.duration_label.is_visible() {
                        tile.duration_label.set_visible(false);
                    }
                    if tile.play_icon.is_visible() {
                        tile.play_icon.set_visible(false);
                    }
                }

                if !tile.overlay.is_visible() {
                    tile.overlay.set_visible(true);
                }

                // O(1) synchronous RAM cache hit path; defer disk/network work by 45ms.
                let hit_full = meta
                    .file
                    .as_ref()
                    .and_then(|f| texture_cache::get_cached_file(f.id, max_size));
                if let Some(tex) = hit_full {
                    tile.picture.set_paintable(Some(&tex));
                } else {
                    if let Some(any_tex) = meta
                        .file
                        .as_ref()
                        .and_then(|f| texture_cache::get_cached_file_any_size(f.id))
                    {
                        tile.picture.set_paintable(Some(&any_tex));
                    } else if let Some(minithumb) = meta
                        .minithumbnail
                        .as_deref()
                        .and_then(texture_cache::get_cached_minithumbnail)
                    {
                        tile.picture.set_paintable(Some(&minithumb));
                    } else {
                        tile.picture.set_paintable(gdk::Paintable::NONE);
                    }
                    deferred_loads.push((message.clone(), meta, tile.picture.clone()));
                }
            }
        }

        if !deferred_loads.is_empty() {
            let source_id = glib::timeout_add_local_once(
                std::time::Duration::from_millis(45),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move || {
                        obj.imp().load_timer.take();
                        if obj.imp().load_generation.get() != gen {
                            return;
                        }
                        for (msg, meta, pic) in deferred_loads {
                            obj.load_tile_texture(&msg, meta, &pic, max_size, gen);
                        }
                    }
                ),
            );
            imp.load_timer.replace(Some(source_id));
        }
    }

    fn create_pooled_tile(&self) -> AlbumTile {
        let overlay = gtk::Overlay::builder()
            .hexpand(true)
            .vexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .build();
        overlay.set_cursor(gdk::Cursor::from_name("pointer", None).as_ref());

        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        overlay.set_child(Some(&picture));

        let duration_label = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_top(6)
            .margin_start(6)
            .visible(false)
            .build();
        duration_label.add_css_class("osd-indicator");
        overlay.add_overlay(&duration_label);

        let play_icon = gtk::Image::builder()
            .icon_name("media-playback-start-symbolic")
            .pixel_size(18)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(34)
            .height_request(34)
            .visible(false)
            .build();
        play_icon.add_css_class("osd-indicator");
        overlay.add_overlay(&play_icon);

        let bound_message: Rc<RefCell<Option<glib::WeakRef<model::Message>>>> =
            Rc::new(RefCell::new(None));
        let bound_for_click = bound_message.clone();
        let click = gtk::GestureClick::builder().button(1).build();
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, n_press, _, _| {
                if n_press == 1 {
                    let message = bound_for_click
                        .borrow()
                        .as_ref()
                        .and_then(glib::WeakRef::upgrade);
                    if let Some(message) = message {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        let parent = obj
                            .root()
                            .and_then(|r| r.downcast::<gtk::Window>().ok());
                        ui::MediaViewer::open_message(parent.as_ref(), &message);
                    }
                }
            }
        ));
        overlay.add_controller(click);

        AlbumTile {
            overlay,
            picture,
            duration_label,
            play_icon,
            bound_message,
            attached_placement: Cell::new(None),
        }
    }

    fn load_tile_texture(
        &self,
        message: &model::Message,
        meta: TileMediaMeta,
        picture: &gtk::Picture,
        max_size: u32,
        gen: u64,
    ) {
        if let Some(file) = meta.file {
            let file_id = file.id;

            // Fast path: O(1) hit in memory-bounded TextureCache
            if let Some(texture) = texture_cache::get_cached_file(file_id, max_size) {
                picture.set_paintable(Some(&texture));
                return;
            }

            // Fast path: show cached minithumbnail if available, otherwise decode off main thread
            if let Some(minithumb) = meta
                .minithumbnail
                .as_deref()
                .and_then(texture_cache::get_cached_minithumbnail)
            {
                picture.set_paintable(Some(&minithumb));
            } else if let Some(mini_data) = meta.minithumbnail.clone() {
                if !mini_data.is_empty() {
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        picture,
                        async move {
                            if let Some(tex) =
                                texture_cache::load_minithumbnail_async(mini_data).await
                            {
                                if obj.imp().load_generation.get() == gen
                                    && picture.paintable().is_none()
                                {
                                    picture.set_paintable(Some(&tex));
                                }
                            }
                        }
                    ));
                }
            }

            if file.local.is_downloading_completed && !file.local.path.is_empty() {
                let path = file.local.path;
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    picture,
                    async move {
                        if let Some(texture) =
                            texture_cache::load_file_texture(file_id, path, max_size).await
                        {
                            if obj.imp().load_generation.get() == gen {
                                picture.set_paintable(Some(&texture));
                            }
                        }
                    }
                ));
            } else {
                let Some(chat) = message.chat() else {
                    return;
                };
                let Some(session) = chat.session() else {
                    return;
                };

                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    session,
                    #[weak]
                    picture,
                    async move {
                        match session.download_file(file_id).await {
                            Ok(downloaded) => {
                                if obj.imp().load_generation.get() != gen
                                    || downloaded.local.path.is_empty()
                                {
                                    return;
                                }
                                if let Some(texture) = texture_cache::load_file_texture(
                                    file_id,
                                    downloaded.local.path,
                                    max_size,
                                )
                                .await
                                {
                                    if obj.imp().load_generation.get() == gen {
                                        picture.set_paintable(Some(&texture));
                                    }
                                }
                            }
                            Err(e) => {
                                log::debug!("Failed to download album tile file {file_id}: {e:?}");
                            }
                        }
                    }
                ));
            }
        } else if let Some(minithumb) = meta
            .minithumbnail
            .as_deref()
            .and_then(texture_cache::get_cached_minithumbnail)
        {
            picture.set_paintable(Some(&minithumb));
        } else if let Some(mini_data) = meta.minithumbnail {
            if !mini_data.is_empty() {
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    picture,
                    async move {
                        if let Some(tex) = texture_cache::load_minithumbnail_async(mini_data).await
                        {
                            if obj.imp().load_generation.get() == gen
                                && picture.paintable().is_none()
                            {
                                picture.set_paintable(Some(&tex));
                            }
                        }
                    }
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_layout_covers_2_to_10_tiles_without_overlap() {
        for count in 2..=10 {
            let aspects = vec![1.0; count];
            let placements = compute_album_layout(count, &aspects);
            assert_eq!(placements.len(), count, "expected {count} placements");

            let mut occupied = std::collections::HashSet::new();
            for p in &placements {
                assert!(p.col >= 0 && p.col + p.col_span <= 6, "out of 6 cols: {p:?}");
                assert!(p.row >= 0 && p.row_span >= 1 && p.col_span >= 1);
                assert!(p.width_request > 0 && p.height_request > 0);
                for c in p.col..p.col + p.col_span {
                    for r in p.row..p.row + p.row_span {
                        assert!(
                            occupied.insert((c, r)),
                            "overlapping cell ({c}, {r}) for count={count}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn album_layout_adapts_to_wide_2up_and_portrait_3up() {
        let wide_2 = compute_album_layout(2, &[1.8, 1.9]);
        assert_eq!(wide_2[0].col_span, 6);
        assert_eq!(wide_2[1].row, 1);

        let portrait_3 = compute_album_layout(3, &[0.6, 1.0, 1.0]);
        assert_eq!(portrait_3[0].row_span, 2);
        assert_eq!(portrait_3[1].col, 4);
        assert_eq!(portrait_3[2].row, 1);
    }

    #[test]
    fn format_video_duration_formats_mm_ss_and_hh_mm_ss() {
        assert_eq!(format_video_duration(0), "0:00");
        assert_eq!(format_video_duration(9), "0:09");
        assert_eq!(format_video_duration(75), "1:15");
        assert_eq!(format_video_duration(3665), "1:01:05");
    }
}
