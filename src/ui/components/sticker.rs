use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::pango;

use crate::model;
use crate::services::texture_cache;
use crate::services::tgs_renderer::{self, TgsPlayer, TgsSlotKind};
use crate::utils;

type OpenSetCallback = Rc<dyn Fn(i64)>;

/// Cap TGS sticker playback frame rate to 60 FPS (native Telegram Lottie ceiling).
const STICKER_TGS_MAX_FPS: f32 = 60.0;

/// Hard cap on simultaneously open GStreamer `MediaFile` pipelines for stickers
/// to prevent Linux file-descriptor exhaustion (`EMFILE`).
const MAX_ACTIVE_STICKER_MEDIA_FILES: usize = 6;
static ACTIVE_STICKER_MEDIA_FILES: AtomicUsize = AtomicUsize::new(0);

fn try_acquire_sticker_media_slot() -> bool {
    let mut current = ACTIVE_STICKER_MEDIA_FILES.load(Ordering::Relaxed);
    while current < MAX_ACTIVE_STICKER_MEDIA_FILES {
        match ACTIVE_STICKER_MEDIA_FILES.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
    false
}

fn release_sticker_media_slot() {
    let _ = ACTIVE_STICKER_MEDIA_FILES.fetch_update(
        Ordering::AcqRel,
        Ordering::Relaxed,
        |cur| cur.checked_sub(1),
    );
}

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Sticker)]
    pub(crate) struct Sticker {
        pub(super) file_id: Cell<i32>,
        pub(super) set_id: Cell<i64>,
        pub(super) load_generation: Cell<u64>,
        pub(super) aspect_ratio: Cell<f64>,
        pub(super) static_only: Cell<bool>,
        pub(super) should_autoplay: Cell<bool>,
        pub(super) media_looped: Cell<bool>,
        pub(super) holds_media_slot: Cell<bool>,
        pub(super) emoji: RefCell<String>,
        pub(super) format: RefCell<Option<tdlib::enums::StickerFormat>>,
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) media_path: RefCell<Option<String>>,
        pub(super) fallback_texture: RefCell<Option<gdk::Texture>>,
        pub(super) webm_animation: RefCell<Option<crate::ui::WebmAnimation>>,
        pub(super) tgs_player: RefCell<Option<TgsPlayer>>,
        pub(super) map_timer: RefCell<Option<glib::SourceId>>,
        pub(super) open_set_callback: RefCell<Option<OpenSetCallback>>,
        pub(super) child: RefCell<Option<gtk::Widget>>,

        #[property(get, set = Self::set_longer_side_size)]
        pub(super) longer_side_size: Cell<i32>,
        #[property(get, set)]
        pub(super) open_set_on_click: Cell<bool>,
    }

    impl std::fmt::Debug for Sticker {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Sticker")
                .field("file_id", &self.file_id.get())
                .field("set_id", &self.set_id.get())
                .field("longer_side_size", &self.longer_side_size.get())
                .field("open_set_on_click", &self.open_set_on_click.get())
                .finish()
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sticker {
        const NAME: &'static str = "PaplSticker";
        type Type = super::Sticker;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Sticker {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            Self::derived_set_property(self, id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            Self::derived_property(self, id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.aspect_ratio.set(1.0);

            let obj = self.obj();
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            click.connect_released(clone!(
                #[weak]
                obj,
                move |gesture, _, _, _| {
                    let imp = obj.imp();
                    let has_hook = imp.open_set_on_click.get()
                        || imp.open_set_callback.borrow().is_some();
                    if has_hook && imp.set_id.get() != 0 {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        obj.open_sticker_set();
                    }
                }
            ));
            obj.add_controller(click);
        }

        fn dispose(&self) {
            self.obj().clear_tgs();
            self.obj().clear_media();
            if let Some(child) = self.child.replace(None) {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Sticker {
        fn map(&self) {
            self.parent_map();
            if !self.static_only.get()
                && self.should_autoplay.get()
                && crate::application::autoplay_animations()
            {
                if self.tgs_player.borrow().is_some() {
                    self.obj().schedule_tgs_start();
                } else {
                    self.obj().schedule_media_load();
                }
            }
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().pause_tgs();
            self.obj().teardown_media_and_restore_fallback();
        }

        fn unrealize(&self) {
            self.obj().pause_tgs();
            self.obj().teardown_media_and_restore_fallback();
            self.parent_unrealize();
        }

        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = self.longer_side_size.get();
            let aspect_ratio = self.aspect_ratio.get().max(0.01);

            let min_size = 1;

            let size = if let gtk::Orientation::Horizontal = orientation {
                if aspect_ratio >= 1.0 {
                    size
                } else {
                    (size as f64 * aspect_ratio) as i32
                }
            } else if aspect_ratio >= 1.0 {
                (size as f64 / aspect_ratio) as i32
            } else {
                size
            }
            .max(min_size);

            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let child = self.child.borrow().clone();
            if let Some(child) = child {
                child.allocate(width, height, baseline, None);
            }
        }
    }

    impl Sticker {
        fn set_longer_side_size(&self, size: i32) {
            if self.longer_side_size.get() != size {
                self.longer_side_size.set(size);
                let label = self
                    .child
                    .borrow()
                    .as_ref()
                    .and_then(|w| w.downcast_ref::<gtk::Label>().cloned());
                if let Some(label) = label {
                    apply_emoji_label_attrs(&label, size);
                }
                self.obj().queue_resize();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sticker(ObjectSubclass<imp::Sticker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn apply_emoji_label_attrs(label: &gtk::Label, widget_size: i32) {
    let pixel_size = ((widget_size.max(24) as f64) * 0.62).round().max(14.0) as i32;
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrSize::new_size_absolute(pixel_size * pango::SCALE));
    label.set_attributes(Some(&attrs));
}

fn is_raster_thumbnail(format: &tdlib::enums::ThumbnailFormat) -> bool {
    matches!(
        format,
        tdlib::enums::ThumbnailFormat::Webp
            | tdlib::enums::ThumbnailFormat::Jpeg
            | tdlib::enums::ThumbnailFormat::Png
            | tdlib::enums::ThumbnailFormat::Gif
    )
}

impl Sticker {
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn with_size(longer_side_size: i32) -> Self {
        glib::Object::builder()
            .property("longer-side-size", longer_side_size)
            .build()
    }

    /// Creates a sticker widget suitable for dense picker grids: renders static
    /// WebP / raster thumbnails / emoji glyphs only (0 GStreamer pipelines).
    pub(crate) fn with_size_static(longer_side_size: i32) -> Self {
        let obj = Self::with_size(longer_side_size);
        obj.imp().static_only.set(true);
        obj
    }

    pub(crate) fn set_id(&self) -> i64 {
        self.imp().set_id.get()
    }

    #[allow(dead_code)]
    pub(crate) fn set_open_set_callback<F: Fn(i64) + 'static>(&self, callback: F) {
        self.imp()
            .open_set_callback
            .replace(Some(Rc::new(callback)));
    }

    pub(crate) fn open_sticker_set(&self) {
        let set_id = self.imp().set_id.get();
        if set_id == 0 {
            return;
        }

        let callback = self.imp().open_set_callback.borrow().clone();
        if let Some(callback) = callback {
            callback(set_id);
            return;
        }

        if let Some(session) = self.imp().session.upgrade() {
            super::emoji_sticker_picker::show_sticker_set_dialog(self, &session, set_id);
        }
    }

    fn target_max_size(&self) -> u32 {
        let configured = self.imp().longer_side_size.get();
        let base = if configured > 0 {
            configured as u32
        } else {
            176
        };
        base.clamp(32, 512) * (self.scale_factor().clamp(1, 3) as u32)
    }

    pub(crate) fn update_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        looped: bool,
        session: model::ClientStateSession,
    ) {
        let imp = self.imp();

        let file_id = sticker.sticker.id;
        imp.session.set(Some(&session));
        imp.set_id.set(sticker.set_id);
        imp.emoji.replace(sticker.emoji.clone());

        if file_id != 0 && imp.file_id.get() == file_id && imp.child.borrow().is_some() {
            imp.media_looped.set(looped);
            let has_tgs = {
                let borrow = imp.tgs_player.borrow();
                if let Some(ref player) = *borrow {
                    player.set_looped(looped);
                    true
                } else {
                    false
                }
            };
            if has_tgs {
                imp.should_autoplay.set(!imp.static_only.get());
                if !imp.static_only.get()
                    && self.is_mapped()
                    && crate::application::autoplay_animations()
                {
                    self.start_tgs_playback(false);
                } else {
                    self.pause_tgs();
                }
                return;
            }
            if let Some(webm) = imp.webm_animation.borrow().clone() {
                imp.should_autoplay.set(true);
                if self.is_mapped()
                    && crate::application::autoplay_animations()
                    && !webm.is_playing()
                {
                    webm.replay();
                }
                return;
            }
            if matches!(
                imp.format.borrow().as_ref(),
                Some(tdlib::enums::StickerFormat::Webm)
            ) && !imp.static_only.get()
                && imp.media_path.borrow().is_some()
            {
                imp.should_autoplay.set(true);
                if self.is_mapped() && crate::application::autoplay_animations() {
                    self.schedule_media_load();
                }
            }
            return;
        }

        imp.file_id.set(file_id);
        imp.format.replace(Some(sticker.format.clone()));

        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        self.clear_tgs();
        self.clear_media();
        imp.should_autoplay.set(false);
        imp.media_looped.set(looped);
        imp.media_path.replace(None);
        imp.fallback_texture.replace(None);

        let aspect_ratio = if sticker.height > 0 {
            sticker.width as f64 / sticker.height as f64
        } else {
            1.0
        };
        if (imp.aspect_ratio.get() - aspect_ratio).abs() > f64::EPSILON {
            imp.aspect_ratio.set(aspect_ratio);
            self.queue_resize();
        }

        let max_size = self.target_max_size();
        let format = sticker.format;
        let thumbnail = sticker.thumbnail;

        match format {
            tdlib::enums::StickerFormat::Webp => {
                if let Some(texture) = texture_cache::get_cached_file(file_id, max_size) {
                    imp.fallback_texture.replace(Some(texture.clone()));
                    self.set_picture_paintable(Some(&texture));
                    return;
                }

                if let Some(any_tex) = texture_cache::get_cached_file_any_size(file_id) {
                    imp.fallback_texture.replace(Some(any_tex.clone()));
                    self.set_picture_paintable(Some(&any_tex));
                } else if let Some(ref thumb) = thumbnail {
                    if is_raster_thumbnail(&thumb.format) {
                        if let Some(thumb_tex) =
                            texture_cache::get_cached_file(thumb.file.id, max_size)
                                .or_else(|| texture_cache::get_cached_file_any_size(thumb.file.id))
                        {
                            imp.fallback_texture.replace(Some(thumb_tex.clone()));
                            self.set_picture_paintable(Some(&thumb_tex));
                        } else {
                            self.set_picture_paintable(gdk::Paintable::NONE);
                        }
                    } else {
                        self.set_picture_paintable(gdk::Paintable::NONE);
                    }
                } else {
                    self.set_picture_paintable(gdk::Paintable::NONE);
                }

                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    session,
                    async move {
                        if sticker.sticker.local.is_downloading_completed
                            && !sticker.sticker.local.path.is_empty()
                        {
                            obj.load_webp_file(sticker.sticker.local.path, file_id, max_size, gen)
                                .await;
                        } else {
                            obj.download_and_load_webp(file_id, max_size, gen, &session)
                                .await;
                        }
                    }
                ));
            }
            tdlib::enums::StickerFormat::Webm => {
                // Fast synchronous path: display cached WebM frame-0 or raster thumbnail immediately
                // so scrolling back never flashes blank or swaps to an emoji label.
                let mut showed_thumb = false;
                if let Some(frame0_tex) = texture_cache::get_cached_file(file_id, max_size)
                    .or_else(|| texture_cache::get_cached_file_any_size(file_id))
                {
                    imp.fallback_texture.replace(Some(frame0_tex.clone()));
                    self.set_picture_paintable(Some(&frame0_tex));
                    showed_thumb = true;
                } else if let Some(ref thumb) = thumbnail {
                    if is_raster_thumbnail(&thumb.format) {
                        let thumb_id = thumb.file.id;
                        if let Some(thumb_tex) = texture_cache::get_cached_file(thumb_id, max_size)
                            .or_else(|| texture_cache::get_cached_file_any_size(thumb_id))
                        {
                            imp.fallback_texture.replace(Some(thumb_tex.clone()));
                            self.set_picture_paintable(Some(&thumb_tex));
                            showed_thumb = true;
                        } else {
                            let thumb_clone = thumb.clone();
                            utils::spawn(clone!(
                                #[weak(rename_to = obj)]
                                self,
                                #[weak]
                                session,
                                async move {
                                    let path = if thumb_clone.file.local.is_downloading_completed
                                        && !thumb_clone.file.local.path.is_empty()
                                    {
                                        Some(thumb_clone.file.local.path)
                                    } else {
                                        session
                                            .download_file(thumb_id)
                                            .await
                                            .ok()
                                            .map(|f| f.local.path)
                                            .filter(|p| !p.is_empty())
                                    };
                                    if let Some(path) = path {
                                        if let Some(tex) = texture_cache::load_file_texture(
                                            thumb_id, path, max_size,
                                        )
                                        .await
                                        {
                                            if obj.imp().load_generation.get() == gen {
                                                obj.imp()
                                                    .fallback_texture
                                                    .replace(Some(tex.clone()));
                                                if obj.imp().webm_animation.borrow().is_none() {
                                                    obj.set_picture_paintable(Some(&tex));
                                                }
                                            }
                                        }
                                    }
                                }
                            ));
                        }
                    }
                }
                if !showed_thumb {
                    self.show_emoji_fallback();
                }

                // In static-only picker grids, never open GStreamer pipelines or download full WebMs.
                if imp.static_only.get() {
                    return;
                }

                imp.should_autoplay.set(true);

                if sticker.sticker.local.is_downloading_completed
                    && !sticker.sticker.local.path.is_empty()
                {
                    imp.media_path
                        .replace(Some(sticker.sticker.local.path.clone()));
                    if self.is_mapped() && crate::application::autoplay_animations() {
                        self.schedule_media_load();
                    }
                    return;
                }

                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    session,
                    async move {
                        match session.download_file(file_id).await {
                            Ok(file) => {
                                if obj.imp().load_generation.get() == gen
                                    && !file.local.path.is_empty()
                                {
                                    obj.imp()
                                        .media_path
                                        .replace(Some(file.local.path.clone()));
                                    if obj.is_mapped()
                                        && crate::application::autoplay_animations()
                                    {
                                        obj.load_media_file(&file.local.path, gen, looped, true);
                                    }
                                }
                            }
                            Err(e) => {
                                log::warn!("Failed to download WebM sticker: {e:?}");
                            }
                        }
                    }
                ));
            }
            tdlib::enums::StickerFormat::Tgs => {
                // Fast synchronous path: display cached vector frame 0 immediately if available.
                let mut showed_frame0 = false;
                if let Some(frame0) = tgs_renderer::get_cached_frame(file_id, max_size, 0) {
                    imp.fallback_texture.replace(Some(frame0.clone()));
                    self.set_picture_paintable(Some(&frame0));
                    showed_frame0 = true;

                    if let Some(anim) = tgs_renderer::get_cached_animation(file_id) {
                        if !imp.static_only.get() {
                            imp.should_autoplay.set(true);
                            imp.tgs_player.replace(Some(TgsPlayer::new(
                                anim,
                                file_id,
                                max_size,
                                looped,
                                STICKER_TGS_MAX_FPS,
                                TgsSlotKind::Sticker,
                            )));
                            if self.is_mapped() && crate::application::autoplay_animations() {
                                self.start_tgs_playback(false);
                            }
                        }
                        return;
                    }
                }

                // While the `.tgs` file downloads/decodes off the main thread, show a cached
                // raster thumbnail if available, otherwise the sticker emoji glyph.
                let mut showed_thumb = showed_frame0;
                if !showed_thumb {
                    if let Some(ref thumb) = thumbnail {
                        if is_raster_thumbnail(&thumb.format) {
                            if let Some(thumb_tex) =
                                texture_cache::get_cached_file(thumb.file.id, max_size)
                            {
                                imp.fallback_texture.replace(Some(thumb_tex.clone()));
                                self.set_picture_paintable(Some(&thumb_tex));
                                showed_thumb = true;
                            }
                        }
                    }
                }
                if !showed_thumb {
                    self.show_emoji_fallback();
                }

                // In static-only picker grids with a raster thumbnail, prefer the lightweight
                // raster thumbnail if the `.tgs` isn't already downloaded locally.
                if imp.static_only.get() {
                    if let Some(ref thumb) = thumbnail {
                        if is_raster_thumbnail(&thumb.format)
                            && !(sticker.sticker.local.is_downloading_completed
                                && !sticker.sticker.local.path.is_empty())
                        {
                            if !showed_thumb {
                                self.spawn_tgs_thumbnail_fallback(
                                    thumb.clone(),
                                    max_size,
                                    gen,
                                    &session,
                                );
                            }
                            return;
                        }
                    }
                }

                let tgs_local_path = if sticker.sticker.local.is_downloading_completed
                    && !sticker.sticker.local.path.is_empty()
                {
                    Some(sticker.sticker.local.path.clone())
                } else {
                    None
                };

                // If the `.tgs` still needs to download, opportunistically display a raster
                // thumbnail in the meantime so the bubble never feels blank.
                if tgs_local_path.is_none() && !showed_thumb {
                    if let Some(ref thumb) = thumbnail {
                        if is_raster_thumbnail(&thumb.format) {
                            self.spawn_tgs_thumbnail_fallback(
                                thumb.clone(),
                                max_size,
                                gen,
                                &session,
                            );
                        }
                    }
                }

                let static_only = imp.static_only.get();
                let fallback_thumb = thumbnail;
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    session,
                    async move {
                        let path = if let Some(path) = tgs_local_path {
                            Some(path)
                        } else {
                            match session.download_file(file_id).await {
                                Ok(file) if !file.local.path.is_empty() => Some(file.local.path),
                                Ok(_) => None,
                                Err(e) => {
                                    log::debug!("Failed to download TGS sticker {file_id}: {e:?}");
                                    None
                                }
                            }
                        };

                        if obj.imp().load_generation.get() != gen {
                            return;
                        }

                        if let Some(path) = path {
                            match tgs_renderer::load_first_frame(file_id, path, max_size).await {
                                Ok((anim, frame0)) => {
                                    if obj.imp().load_generation.get() != gen {
                                        return;
                                    }
                                    obj.imp().fallback_texture.replace(Some(frame0.clone()));
                                    obj.set_picture_paintable(Some(&frame0));

                                    if !static_only {
                                        obj.imp().should_autoplay.set(true);
                                        obj.imp().tgs_player.replace(Some(TgsPlayer::new(
                                            anim,
                                            file_id,
                                            max_size,
                                            looped,
                                            STICKER_TGS_MAX_FPS,
                                            TgsSlotKind::Sticker,
                                        )));
                                        if obj.is_mapped()
                                            && crate::application::autoplay_animations()
                                        {
                                            obj.start_tgs_playback(false);
                                        }
                                    }
                                    return;
                                }
                                Err(e) => {
                                    log::debug!(
                                        "Pure-Rust TGS render failed for file_id={file_id}, falling back to static thumbnail: {e}"
                                    );
                                }
                            }
                        }

                        // Graceful fallback if TGS download/parse/render failed.
                        if obj.imp().load_generation.get() == gen
                            && obj.imp().fallback_texture.borrow().is_none()
                        {
                            if let Some(thumb) = fallback_thumb {
                                if is_raster_thumbnail(&thumb.format) {
                                    obj.spawn_tgs_thumbnail_fallback(
                                        thumb,
                                        max_size,
                                        gen,
                                        &session,
                                    );
                                }
                            }
                        }
                    }
                ));
            }
        }
    }

    pub(crate) fn play_animation(&self) {
        let has_tgs = self.imp().tgs_player.borrow().is_some();
        if has_tgs {
            let is_playing = self
                .imp()
                .tgs_player
                .borrow()
                .as_ref()
                .is_some_and(TgsPlayer::is_playing);
            if is_playing {
                self.pause_tgs();
            } else if !self.imp().static_only.get() {
                self.start_tgs_playback(true);
            }
            return;
        }

        let webm = self.imp().webm_animation.borrow().clone();
        if let Some(webm) = webm {
            webm.replay();
            return;
        }

        if !self.imp().static_only.get() && self.imp().media_path.borrow().is_some() {
            self.ensure_media_loaded(true);
            return;
        }

        if matches!(
            self.imp().format.borrow().as_ref(),
            Some(tdlib::enums::StickerFormat::Tgs)
        ) && self.imp().open_set_on_click.get()
            && self.imp().set_id.get() != 0
        {
            self.open_sticker_set();
        }
    }

    pub(crate) fn pause_animation(&self) {
        self.pause_tgs();
        self.teardown_media_and_restore_fallback();
    }

    fn start_tgs_playback(&self, manual: bool) {
        if self.imp().static_only.get() || !self.is_mapped() {
            return;
        }
        let gen = self.imp().load_generation.get();
        let weak = self.downgrade();
        if let Some(ref player) = *self.imp().tgs_player.borrow() {
            player.start(self, manual, move |tex| {
                if let Some(obj) = weak.upgrade() {
                    if obj.imp().load_generation.get() == gen {
                        obj.set_picture_paintable(Some(tex));
                    }
                }
            });
        }
    }

    fn schedule_tgs_start(&self) {
        let imp = self.imp();
        if imp.static_only.get()
            || !self.is_mapped()
            || !crate::application::autoplay_animations()
            || imp.map_timer.borrow().is_some()
        {
            return;
        }
        let gen = imp.load_generation.get();
        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(70),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().map_timer.take();
                    if obj.imp().load_generation.get() == gen
                        && obj.is_mapped()
                        && crate::application::autoplay_animations()
                    {
                        obj.start_tgs_playback(false);
                    }
                }
            ),
        );
        imp.map_timer.replace(Some(source_id));
    }

    fn pause_tgs(&self) {
        if let Some(id) = self.imp().map_timer.take() {
            id.remove();
        }
        if let Some(ref player) = *self.imp().tgs_player.borrow() {
            player.pause();
        }
    }

    fn clear_tgs(&self) {
        if let Some(id) = self.imp().map_timer.take() {
            id.remove();
        }
        if let Some(player) = self.imp().tgs_player.take() {
            player.pause();
        }
    }

    fn spawn_tgs_thumbnail_fallback(
        &self,
        thumb: tdlib::types::Thumbnail,
        max_size: u32,
        gen: u64,
        session: &model::ClientStateSession,
    ) {
        let thumb_id = thumb.file.id;
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let path = if thumb.file.local.is_downloading_completed
                    && !thumb.file.local.path.is_empty()
                {
                    Some(thumb.file.local.path)
                } else {
                    session
                        .download_file(thumb_id)
                        .await
                        .ok()
                        .map(|f| f.local.path)
                        .filter(|p| !p.is_empty())
                };

                if let Some(path) = path {
                    if let Some(tex) =
                        texture_cache::load_file_texture(thumb_id, path, max_size).await
                    {
                        if obj.imp().load_generation.get() == gen
                            && obj.imp().tgs_player.borrow().is_none()
                        {
                            obj.imp().fallback_texture.replace(Some(tex.clone()));
                            obj.set_picture_paintable(Some(&tex));
                        }
                    }
                }
            }
        ));
    }

    fn ensure_media_loaded(&self, play: bool) {
        let imp = self.imp();
        if imp.static_only.get() {
            return;
        }
        if let Some(webm) = imp.webm_animation.borrow().clone() {
            if play && !webm.is_playing() {
                webm.replay();
            }
            return;
        }
        let Some(path) = imp.media_path.borrow().clone() else {
            return;
        };
        let gen = imp.load_generation.get();
        let looped = imp.media_looped.get();
        self.load_media_file(&path, gen, looped, play);
    }

    fn teardown_media_and_restore_fallback(&self) {
        let had_media = self.imp().webm_animation.borrow().is_some();
        self.clear_media();
        if had_media {
            let fallback = self.imp().fallback_texture.borrow().clone();
            if let Some(tex) = fallback {
                self.set_picture_paintable(Some(&tex));
            } else {
                self.show_emoji_fallback();
            }
        }
    }

    fn schedule_media_load(&self) {
        let imp = self.imp();
        if imp.static_only.get()
            || imp.webm_animation.borrow().is_some()
            || imp.map_timer.borrow().is_some()
            || imp.media_path.borrow().is_none()
        {
            return;
        }
        let gen = imp.load_generation.get();
        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(220),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().map_timer.take();
                    if obj.imp().load_generation.get() == gen
                        && obj.is_mapped()
                        && crate::application::autoplay_animations()
                    {
                        obj.ensure_media_loaded(true);
                    }
                }
            ),
        );
        imp.map_timer.replace(Some(source_id));
    }

    fn clear_media(&self) {
        let imp = self.imp();
        if let Some(id) = imp.map_timer.take() {
            id.remove();
        }
        if let Some(webm) = imp.webm_animation.take() {
            webm.stop();
        }
        if imp.holds_media_slot.replace(false) {
            release_sticker_media_slot();
        }
    }

    async fn download_and_load_webp(
        &self,
        file_id: i32,
        max_size: u32,
        gen: u64,
        session: &model::ClientStateSession,
    ) {
        match session.download_file(file_id).await {
            Ok(file) => {
                if self.imp().load_generation.get() == gen {
                    self.load_webp_file(file.local.path, file_id, max_size, gen)
                        .await;
                }
            }
            Err(e) => {
                log::warn!("Failed to download a sticker: {e:?}");
            }
        }
    }

    async fn load_webp_file(&self, path: String, file_id: i32, max_size: u32, gen: u64) {
        if let Some(texture) = texture_cache::load_file_texture(file_id, path, max_size).await {
            if self.imp().load_generation.get() == gen {
                self.imp().fallback_texture.replace(Some(texture.clone()));
                self.set_picture_paintable(Some(&texture));
            }
        }
    }

    fn load_media_file(&self, path: &str, gen: u64, looped: bool, play: bool) {
        let imp = self.imp();
        if imp.load_generation.get() != gen || imp.static_only.get() {
            return;
        }
        if !play && !self.is_mapped() {
            return;
        }

        self.clear_media();
        if !try_acquire_sticker_media_slot() {
            return;
        }
        imp.holds_media_slot.set(true);

        let webm = crate::ui::WebmAnimation::new(path, looped);
        // Keep the existing thumbnail / cached frame-0 visible inside WebmAnimation until
        // the worker delivers frame 0, eliminating the transparent flash during scrolling.
        if let Some(fallback) = imp.fallback_texture.borrow().as_ref() {
            webm.set_initial_paintable(Some(fallback));
        }
        let file_id = imp.file_id.get();
        let max_size = self.target_max_size();
        webm.set_first_frame_callback(clone!(
            #[weak(rename_to = obj)]
            self,
            move |tex| {
                if obj.imp().load_generation.get() == gen {
                    obj.imp().fallback_texture.replace(Some(tex.clone()));
                    texture_cache::insert_cached_file(file_id, max_size, tex.clone());
                }
            }
        ));
        webm.connect_error(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if obj.imp().load_generation.get() == gen {
                    obj.teardown_media_and_restore_fallback();
                }
            }
        ));

        imp.webm_animation.replace(Some(webm.clone()));
        self.set_child(Some(webm.upcast()));
    }

    fn set_picture_paintable(&self, paintable: Option<&impl IsA<gdk::Paintable>>) {
        let imp = self.imp();
        let existing_picture = imp
            .child
            .borrow()
            .as_ref()
            .and_then(|w| w.downcast_ref::<gtk::Picture>().cloned());

        if let Some(picture) = existing_picture {
            picture.set_paintable(paintable);
        } else {
            let picture = gtk::Picture::new();
            picture.set_can_shrink(true);
            picture.set_content_fit(gtk::ContentFit::Contain);
            picture.set_paintable(paintable);
            self.set_child(Some(picture.upcast()));
        }
    }

    fn show_emoji_fallback(&self) {
        let imp = self.imp();
        let emoji = {
            let stored = imp.emoji.borrow();
            if stored.is_empty() {
                "😀".to_string()
            } else {
                stored.clone()
            }
        };

        let existing_label = imp
            .child
            .borrow()
            .as_ref()
            .and_then(|w| w.downcast_ref::<gtk::Label>().cloned());

        let size = imp.longer_side_size.get();
        if let Some(label) = existing_label {
            label.set_text(&emoji);
            apply_emoji_label_attrs(&label, size);
        } else {
            let label = gtk::Label::new(Some(&emoji));
            label.set_halign(gtk::Align::Center);
            label.set_valign(gtk::Align::Center);
            label.set_can_focus(false);
            label.set_can_target(false);
            apply_emoji_label_attrs(&label, size);
            self.set_child(Some(label.upcast()));
        }
    }

    fn set_child(&self, child: Option<gtk::Widget>) {
        let imp = self.imp();

        if let Some(ref child) = child {
            child.set_parent(self);
        }

        if let Some(old) = imp.child.replace(child) {
            old.unparent();
        }
    }
}
