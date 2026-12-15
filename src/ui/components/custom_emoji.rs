use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use adw::prelude::*;
use adw::subclass::prelude::*;
use async_channel::bounded;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::pango;

use crate::model;
use crate::services::texture_cache::{self, ByteBoundedLru};
use crate::services::tgs_renderer::{self, TgsPlayer, TgsSlotKind};
use crate::utils;

const DEFAULT_ICON_SIZE: i32 = 20;
const EMOJI_TGS_MAX_FPS: f32 = 30.0;
const MAX_CACHED_STICKERS: usize = 4096;
const MAX_MISSING_IDS: usize = 1024;
const BATCH_CHUNK_SIZE: usize = 100;

#[derive(Default)]
struct PendingBatch {
    ids: Vec<i64>,
    seen: HashSet<i64>,
    scheduled: bool,
}


struct CustomEmojiCacheState<V = tdlib::types::Sticker> {
    stickers: ByteBoundedLru<i64, V>,
    missing: HashSet<i64>,
    missing_order: VecDeque<i64>,
    in_flight: HashMap<i64, Vec<async_channel::Sender<Option<V>>>>,
    pending_batches: HashMap<i32, PendingBatch>,
}

impl<V> Default for CustomEmojiCacheState<V> {
    fn default() -> Self {
        Self::with_max_cached(MAX_CACHED_STICKERS)
    }
}

impl<V> CustomEmojiCacheState<V> {
    fn with_max_cached(max_cached: usize) -> Self {
        Self {
            stickers: ByteBoundedLru::new(max_cached),
            missing: HashSet::new(),
            missing_order: VecDeque::new(),
            in_flight: HashMap::new(),
            pending_batches: HashMap::new(),
        }
    }

    fn get_sticker(&mut self, id: i64) -> Option<V>
    where
        V: Clone,
    {
        self.stickers.get(&id).cloned()
    }

    fn insert_sticker(&mut self, id: i64, sticker: V) {
        self.missing.remove(&id);
        self.stickers.insert(id, sticker, 1);
    }

    fn mark_missing(&mut self, id: i64) {
        if self.stickers.contains_key(&id) || self.missing.contains(&id) {
            return;
        }
        if self.missing_order.len() >= MAX_MISSING_IDS {
            if let Some(oldest) = self.missing_order.pop_front() {
                self.missing.remove(&oldest);
            }
        }
        self.missing.insert(id);
        self.missing_order.push_back(id);
    }
}

thread_local! {
    static CUSTOM_EMOJI_CACHE: RefCell<CustomEmojiCacheState> =
        RefCell::new(CustomEmojiCacheState::default());
    static EMOJI_REACTION_CACHE: RefCell<HashMap<String, tdlib::types::Sticker>> =
        RefCell::new(HashMap::new());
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

fn extract_custom_emoji_id(sticker: &tdlib::types::Sticker) -> Option<i64> {
    match &sticker.full_type {
        tdlib::enums::StickerFullType::CustomEmoji(data) => Some(data.custom_emoji_id),
        _ => None,
    }
}

fn custom_emoji_texture_file(sticker: &tdlib::types::Sticker) -> Option<&tdlib::types::File> {
    match sticker.format {
        tdlib::enums::StickerFormat::Webp => Some(&sticker.sticker),
        tdlib::enums::StickerFormat::Tgs | tdlib::enums::StickerFormat::Webm => sticker
            .thumbnail
            .as_ref()
            .filter(|t| is_raster_thumbnail(&t.format))
            .map(|t| &t.file),
    }
}

/// Shared batched cache and resolver for Telegram custom emoji stickers and decoded textures.
pub(crate) struct CustomEmojiCache;

impl CustomEmojiCache {
    /// Returns cached sticker metadata synchronously if already resolved,
    /// refreshing its LRU recency.
    pub(crate) fn get_cached(custom_emoji_id: i64) -> Option<tdlib::types::Sticker> {
        if custom_emoji_id == 0 {
            return None;
        }
        CUSTOM_EMOJI_CACHE.with(|cache| cache.borrow_mut().get_sticker(custom_emoji_id))
    }

    /// Inserts an already-fetched custom emoji sticker into the in-memory cache.
    pub(crate) fn insert_sticker(sticker: tdlib::types::Sticker) {
        if let Some(id) = extract_custom_emoji_id(&sticker) {
            CUSTOM_EMOJI_CACHE.with(|cache| {
                cache.borrow_mut().insert_sticker(id, sticker);
            });
        }
    }

    /// Synchronous fast-path returning both cached sticker metadata and its decoded `gdk::Texture`.
    pub(crate) fn try_get_cached_texture(
        custom_emoji_id: i64,
        max_size: u32,
    ) -> Option<(tdlib::types::Sticker, gdk::Texture)> {
        let sticker = Self::get_cached(custom_emoji_id)?;
        if matches!(sticker.format, tdlib::enums::StickerFormat::Tgs) {
            if let Some(frame0) = tgs_renderer::get_cached_frame(sticker.sticker.id, max_size, 0) {
                return Some((sticker, frame0));
            }
        }
        let file = custom_emoji_texture_file(&sticker)?;
        let texture = texture_cache::get_cached_file(file.id, max_size)?;
        Some((sticker, texture))
    }

    fn enqueue_lookup(
        session: &model::ClientStateSession,
        custom_emoji_id: i64,
    ) -> Result<Option<tdlib::types::Sticker>, async_channel::Receiver<Option<tdlib::types::Sticker>>>
    {
        if custom_emoji_id == 0 {
            return Ok(None);
        }

        let client_id = session.client_().id();
        CUSTOM_EMOJI_CACHE.with(|cache| {
            let mut state = cache.borrow_mut();
            if let Some(sticker) = state.get_sticker(custom_emoji_id) {
                return Ok(Some(sticker));
            }
            if state.missing.contains(&custom_emoji_id) {
                return Ok(None);
            }

            let (tx, rx) = bounded(1);
            let already_in_flight = state.in_flight.contains_key(&custom_emoji_id);
            state
                .in_flight
                .entry(custom_emoji_id)
                .or_default()
                .push(tx);

            if !already_in_flight {
                let batch = state.pending_batches.entry(client_id).or_default();
                if batch.seen.insert(custom_emoji_id) {
                    batch.ids.push(custom_emoji_id);
                }
                if !batch.scheduled {
                    batch.scheduled = true;
                    let weak_session = session.downgrade();
                    glib::idle_add_local_once(move || {
                        Self::flush_pending_batch(client_id, weak_session);
                    });
                }
            }

            Err(rx)
        })
    }

    /// Resolves a single custom emoji sticker, coalescing concurrent lookups in the same frame
    /// into batched `ClientStateSession::get_custom_emoji_stickers` RPCs.
    pub(crate) async fn get_or_fetch(
        session: &model::ClientStateSession,
        custom_emoji_id: i64,
    ) -> Option<tdlib::types::Sticker> {
        match Self::enqueue_lookup(session, custom_emoji_id) {
            Ok(hit) => hit,
            Err(rx) => rx.recv().await.ok().flatten(),
        }
    }

    /// Prefetches a batch of custom emoji IDs into the cache, deduplicating against already cached
    /// or in-flight entries and coalescing all lookups into a single batched RPC.
    #[allow(dead_code)]
    pub(crate) async fn fetch_batch(
        session: &model::ClientStateSession,
        custom_emoji_ids: Vec<i64>,
    ) -> HashMap<i64, tdlib::types::Sticker> {
        let mut results = HashMap::new();
        let mut receivers = Vec::new();
        let mut seen = HashSet::new();

        // Enqueue every missing ID synchronously before awaiting so all IDs coalesce into one batch.
        for id in custom_emoji_ids {
            if id == 0 || !seen.insert(id) {
                continue;
            }
            match Self::enqueue_lookup(session, id) {
                Ok(Some(sticker)) => {
                    results.insert(id, sticker);
                }
                Ok(None) => {}
                Err(rx) => {
                    receivers.push((id, rx));
                }
            }
        }

        for (id, rx) in receivers {
            if let Some(sticker) = rx.recv().await.ok().flatten() {
                results.insert(id, sticker);
            }
        }

        results
    }

    /// Resolves a custom emoji sticker and asynchronously downloads/decodes its thumbnail texture
    /// via `texture_cache`.
    pub(crate) async fn load_texture(
        session: &model::ClientStateSession,
        custom_emoji_id: i64,
        max_size: u32,
    ) -> Option<(tdlib::types::Sticker, Option<gdk::Texture>)> {
        let sticker = Self::get_or_fetch(session, custom_emoji_id).await?;
        let texture = Self::load_texture_for_sticker(session, &sticker, max_size).await;
        Some((sticker, texture))
    }

    /// Asynchronously downloads and decodes the thumbnail or vector TGS frame-0 texture
    /// for an already-known sticker.
    pub(crate) async fn load_texture_for_sticker(
        session: &model::ClientStateSession,
        sticker: &tdlib::types::Sticker,
        max_size: u32,
    ) -> Option<gdk::Texture> {
        if matches!(sticker.format, tdlib::enums::StickerFormat::Tgs) {
            let tgs_file = &sticker.sticker;
            if let Some(cached) = tgs_renderer::get_cached_frame(tgs_file.id, max_size, 0) {
                return Some(cached);
            }
            let tgs_path =
                if tgs_file.local.is_downloading_completed && !tgs_file.local.path.is_empty() {
                    Some(tgs_file.local.path.clone())
                } else {
                    match session.download_file_with_priority(tgs_file.id, 24).await {
                        Ok(downloaded) if !downloaded.local.path.is_empty() => {
                            Some(downloaded.local.path)
                        }
                        Ok(_) => None,
                        Err(e) => {
                            log::debug!(
                                "Failed to download TGS custom emoji file {}: {e:?}",
                                tgs_file.id
                            );
                            None
                        }
                    }
                };
            if let Some(path) = tgs_path {
                match tgs_renderer::load_first_frame(tgs_file.id, path, max_size).await {
                    Ok((_, frame0)) => return Some(frame0),
                    Err(e) => {
                        log::debug!(
                            "Failed to render TGS custom emoji file {}: {e}",
                            tgs_file.id
                        );
                    }
                }
            }
        }

        let file = custom_emoji_texture_file(sticker)?;
        if let Some(cached) = texture_cache::get_cached_file(file.id, max_size) {
            return Some(cached);
        }

        let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
            file.local.path.clone()
        } else {
            match session.download_file_with_priority(file.id, 24).await {
                Ok(downloaded) if !downloaded.local.path.is_empty() => downloaded.local.path,
                Ok(_) => return None,
                Err(e) => {
                    log::debug!("Failed to download custom emoji file {}: {e:?}", file.id);
                    return None;
                }
            }
        };

        texture_cache::load_file_texture(file.id, path, max_size).await
    }

    fn flush_pending_batch(
        client_id: i32,
        weak_session: glib::WeakRef<model::ClientStateSession>,
    ) {
        let ids = CUSTOM_EMOJI_CACHE.with(|cache| {
            let mut state = cache.borrow_mut();
            state
                .pending_batches
                .remove(&client_id)
                .map(|b| b.ids)
                .unwrap_or_default()
        });

        if ids.is_empty() {
            return;
        }

        let Some(session) = weak_session.upgrade() else {
            let waiters = CUSTOM_EMOJI_CACHE.with(|cache| {
                let mut state = cache.borrow_mut();
                let mut all_waiters = Vec::new();
                for id in &ids {
                    if let Some(w) = state.in_flight.remove(id) {
                        all_waiters.extend(w);
                    }
                }
                all_waiters
            });
            for tx in waiters {
                let _ = tx.try_send(None);
            }
            return;
        };

        for chunk in ids.chunks(BATCH_CHUNK_SIZE) {
            let chunk_ids = chunk.to_vec();
            let session = session.clone();
            utils::spawn(async move {
                let response = session.get_custom_emoji_stickers(chunk_ids.clone()).await;

                let mut resolved: HashMap<i64, tdlib::types::Sticker> = HashMap::new();
                match response {
                    Ok(stickers) => {
                        for sticker in stickers {
                            if let Some(id) = extract_custom_emoji_id(&sticker) {
                                resolved.insert(id, sticker);
                            }
                        }
                    }
                    Err(e) => {
                        log::debug!("get_custom_emoji_stickers failed: {e:?}");
                    }
                }

                let notifications = CUSTOM_EMOJI_CACHE.with(|cache| {
                    let mut state = cache.borrow_mut();
                    let mut out = Vec::with_capacity(chunk_ids.len());
                    for id in chunk_ids {
                        let sticker = resolved.remove(&id);
                        if let Some(ref s) = sticker {
                            state.insert_sticker(id, s.clone());
                        } else {
                            state.mark_missing(id);
                        }
                        if let Some(waiters) = state.in_flight.remove(&id) {
                            out.push((waiters, sticker));
                        }
                    }
                    out
                });

                for (waiters, sticker) in notifications {
                    for tx in waiters {
                        let _ = tx.try_send(sticker.clone());
                    }
                }
            });
        }
    }
}

mod icon_imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::CustomEmojiIcon)]
    pub(crate) struct CustomEmojiIcon {
        pub(super) load_generation: Cell<u64>,
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) tgs_player: RefCell<Option<TgsPlayer>>,

        #[property(get, set = Self::set_custom_emoji_id)]
        pub(super) custom_emoji_id: Cell<i64>,
        #[property(get, set = Self::set_size, default = DEFAULT_ICON_SIZE)]
        pub(super) size: Cell<i32>,
        #[property(get, set)]
        pub(super) fallback_emoji: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CustomEmojiIcon {
        const NAME: &'static str = "PaplCustomEmojiIcon";
        type Type = super::CustomEmojiIcon;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("customemojiicon");
        }
    }

    impl ObjectImpl for CustomEmojiIcon {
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
            if self.size.get() <= 0 {
                self.size.set(DEFAULT_ICON_SIZE);
            }
            let obj = self.obj();
            let s = self.size.get();
            obj.set_size_request(s, s);
            obj.set_valign(gtk::Align::Center);
            obj.set_halign(gtk::Align::Center);
        }

        fn dispose(&self) {
            self.obj().clear_tgs();
            if let Some(child) = self.child.replace(None) {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for CustomEmojiIcon {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let s = self.size.get().max(12);
            (s, s, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn map(&self) {
            self.parent_map();
            if crate::application::autoplay_animations() {
                self.obj().start_tgs_playback();
            }
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().pause_tgs();
        }

        fn unrealize(&self) {
            self.obj().pause_tgs();
            self.parent_unrealize();
        }
    }

    impl CustomEmojiIcon {
        fn set_custom_emoji_id(&self, id: i64) {
            self.custom_emoji_id.set(id);
        }

        fn set_size(&self, size: i32) {
            let size = size.max(12);
            if self.size.get() != size {
                self.size.set(size);
                self.obj().set_size_request(size, size);
                let label = self
                    .child
                    .borrow()
                    .as_ref()
                    .and_then(|w| w.downcast_ref::<gtk::Label>().cloned());
                if let Some(label) = label {
                    apply_small_emoji_attrs(&label, size);
                }
                self.obj().queue_resize();
            }
        }
    }
}

glib::wrapper! {
    /// Reusable widget rendering a Telegram custom emoji at a compact icon size (default 20x20px).
    pub(crate) struct CustomEmojiIcon(ObjectSubclass<icon_imp::CustomEmojiIcon>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn apply_small_emoji_attrs(label: &gtk::Label, icon_size: i32) {
    let pixel_size = ((icon_size.max(12) as f64) * 0.82).round() as i32;
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrSize::new_size_absolute(pixel_size * pango::SCALE));
    label.set_attributes(Some(&attrs));
}

impl CustomEmojiIcon {
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn with_size(size: i32) -> Self {
        glib::Object::builder()
            .property("size", size.max(12))
            .build()
    }

    pub(crate) fn clear(&self) {
        let imp = self.imp();
        imp.load_generation
            .set(imp.load_generation.get().wrapping_add(1));
        self.clear_tgs();
        imp.custom_emoji_id.set(0);
        imp.fallback_emoji.replace(String::new());
        if self.has_css_class("needs-repainting") {
            self.remove_css_class("needs-repainting");
        }
        // Keep the existing inner Picture/Label alive for zero-churn pooling across binds.
        if let Some(child) = imp.child.borrow().as_ref() {
            if let Some(pic) = child.downcast_ref::<gtk::Picture>() {
                pic.set_paintable(gdk::Paintable::NONE);
            } else if let Some(lbl) = child.downcast_ref::<gtk::Label>() {
                lbl.set_text("");
            }
        }
    }

    /// Displays a plain Unicode emoji fallback directly at this icon's configured pixel size.
    pub(crate) fn set_fallback_text(&self, text: &str) {
        let imp = self.imp();
        self.clear_tgs();
        imp.load_generation
            .set(imp.load_generation.get().wrapping_add(1));
        imp.custom_emoji_id.set(0);
        imp.fallback_emoji.replace(text.to_string());
        if self.has_css_class("needs-repainting") {
            self.remove_css_class("needs-repainting");
        }
        self.show_emoji_text(text);
        self.set_tooltip_text(if text.is_empty() { None } else { Some(text) });
    }

    /// Displays an authentic Telegram emoji reaction sticker via TDLib `get_emoji_reaction`,
    /// falling back immediately to a properly sized Unicode emoji while loading.
    pub(crate) fn set_emoji_reaction(&self, emoji: &str, session: &model::ClientStateSession) {
        if let Some(cached) = EMOJI_REACTION_CACHE.with(|c| c.borrow().get(emoji).cloned()) {
            self.set_sticker(cached, session);
            return;
        }

        let imp = self.imp();
        self.clear_tgs();
        imp.custom_emoji_id.set(0);
        imp.fallback_emoji.replace(emoji.to_string());
        if self.has_css_class("needs-repainting") {
            self.remove_css_class("needs-repainting");
        }
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        self.show_emoji_text(emoji);
        self.set_tooltip_text(Some(emoji));

        let emoji_owned = emoji.to_string();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                match session.get_emoji_reaction(emoji_owned.clone()).await {
                    Ok(reaction) => {
                        let sticker = reaction.static_icon;
                        EMOJI_REACTION_CACHE.with(|c| {
                            c.borrow_mut().insert(emoji_owned, sticker.clone());
                        });
                        if obj.imp().load_generation.get() == gen {
                            obj.set_sticker(sticker, &session);
                        }
                    }
                    Err(e) => {
                        log::debug!("get_emoji_reaction({emoji_owned}) failed: {e:?}");
                    }
                }
            }
        ));
    }

    #[allow(dead_code)]
    pub(crate) fn pause_animation(&self) {
        self.pause_tgs();
    }

    fn start_tgs_playback(&self) {
        if !self.is_mapped() || !crate::application::autoplay_animations() {
            return;
        }
        let gen = self.imp().load_generation.get();
        let weak = self.downgrade();
        if let Some(ref player) = *self.imp().tgs_player.borrow() {
            player.start(self, false, move |tex| {
                if let Some(obj) = weak.upgrade() {
                    if obj.imp().load_generation.get() == gen {
                        obj.set_picture_paintable(Some(tex));
                    }
                }
            });
        }
    }

    fn pause_tgs(&self) {
        if let Some(ref player) = *self.imp().tgs_player.borrow() {
            player.pause();
        }
    }

    fn clear_tgs(&self) {
        if let Some(player) = self.imp().tgs_player.take() {
            player.pause();
        }
    }

    fn attach_cached_tgs_if_ready(&self, sticker: &tdlib::types::Sticker, max_size: u32) -> bool {
        if !matches!(sticker.format, tdlib::enums::StickerFormat::Tgs) {
            return false;
        }
        let file_id = sticker.sticker.id;
        let Some(anim) = tgs_renderer::get_cached_animation(file_id) else {
            return false;
        };
        self.imp().tgs_player.replace(Some(TgsPlayer::new(
            anim,
            file_id,
            max_size,
            true,
            EMOJI_TGS_MAX_FPS,
            TgsSlotKind::CustomEmoji,
        )));
        if self.is_mapped() && crate::application::autoplay_animations() {
            self.start_tgs_playback();
        }
        true
    }

    fn target_max_size(&self) -> u32 {
        let base = self.imp().size.get().max(DEFAULT_ICON_SIZE) as u32;
        base * (self.scale_factor().clamp(1, 3) as u32)
    }

    /// Binds this icon to a `custom_emoji_id`, resolving metadata and thumbnail asynchronously
    /// via `CustomEmojiCache` (with synchronous cache fast-path).
    pub(crate) fn set_custom_emoji(
        &self,
        custom_emoji_id: i64,
        session: &model::ClientStateSession,
        fallback_emoji: Option<&str>,
    ) {
        let imp = self.imp();
        let fallback = fallback_emoji.unwrap_or_default().to_string();

        if custom_emoji_id == 0 {
            self.clear();
            if !fallback.is_empty() {
                imp.fallback_emoji.replace(fallback.clone());
                self.show_emoji_text(&fallback);
            }
            return;
        }

        if imp.custom_emoji_id.get() == custom_emoji_id && imp.child.borrow().is_some() {
            if self.is_mapped() && crate::application::autoplay_animations() {
                self.start_tgs_playback();
            } else {
                self.pause_tgs();
            }
            return;
        }

        self.clear_tgs();
        imp.custom_emoji_id.set(custom_emoji_id);
        imp.fallback_emoji.replace(fallback.clone());
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let max_size = self.target_max_size();

        let mut showed_cached_texture = false;
        if let Some((sticker, texture)) =
            CustomEmojiCache::try_get_cached_texture(custom_emoji_id, max_size)
        {
            self.apply_repainting(&sticker);
            self.set_tooltip_from_sticker(&sticker);
            self.set_picture_paintable(Some(&texture));
            showed_cached_texture = true;
            let is_tgs = matches!(sticker.format, tdlib::enums::StickerFormat::Tgs);
            if !is_tgs || self.attach_cached_tgs_if_ready(&sticker, max_size) {
                return;
            }
        }

        if !showed_cached_texture {
            if !fallback.is_empty() {
                self.show_emoji_text(&fallback);
            } else if let Some(cached) = CustomEmojiCache::get_cached(custom_emoji_id) {
                if !cached.emoji.is_empty() {
                    self.show_emoji_text(&cached.emoji);
                }
            }
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let Some((sticker, texture)) =
                    CustomEmojiCache::load_texture(&session, custom_emoji_id, max_size).await
                else {
                    return;
                };

                if obj.imp().load_generation.get() != gen {
                    return;
                }

                obj.apply_resolved_sticker(&session, sticker, texture, max_size, gen)
                    .await;
            }
        ));
    }

    /// Binds this icon directly to an already-fetched `tdlib::types::Sticker`.
    pub(crate) fn set_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        let custom_emoji_id = extract_custom_emoji_id(&sticker).unwrap_or(sticker.id);
        self.clear_tgs();
        imp.custom_emoji_id.set(custom_emoji_id);
        imp.fallback_emoji.replace(sticker.emoji.clone());

        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        self.apply_repainting(&sticker);
        self.set_tooltip_from_sticker(&sticker);

        let max_size = self.target_max_size();
        let mut showed_cached_texture = false;
        if matches!(sticker.format, tdlib::enums::StickerFormat::Tgs) {
            if let Some(frame0) =
                tgs_renderer::get_cached_frame(sticker.sticker.id, max_size, 0)
            {
                self.set_picture_paintable(Some(&frame0));
                showed_cached_texture = true;
                if self.attach_cached_tgs_if_ready(&sticker, max_size) {
                    return;
                }
            }
        }
        if !showed_cached_texture {
            if let Some(file) = custom_emoji_texture_file(&sticker) {
                if let Some(cached) = texture_cache::get_cached_file(file.id, max_size) {
                    self.set_picture_paintable(Some(&cached));
                    showed_cached_texture = true;
                    if !matches!(sticker.format, tdlib::enums::StickerFormat::Tgs) {
                        return;
                    }
                }
            }
        }

        if !showed_cached_texture && !sticker.emoji.is_empty() {
            self.show_emoji_text(&sticker.emoji);
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let texture =
                    CustomEmojiCache::load_texture_for_sticker(&session, &sticker, max_size).await;
                if obj.imp().load_generation.get() != gen {
                    return;
                }
                obj.apply_resolved_sticker(&session, sticker, texture, max_size, gen)
                    .await;
            }
        ));
    }

    async fn apply_resolved_sticker(
        &self,
        _session: &model::ClientStateSession,
        sticker: tdlib::types::Sticker,
        texture: Option<gdk::Texture>,
        max_size: u32,
        _gen: u64,
    ) {
        self.apply_repainting(&sticker);
        self.set_tooltip_from_sticker(&sticker);

        if let Some(texture) = texture {
            self.set_picture_paintable(Some(&texture));
            self.attach_cached_tgs_if_ready(&sticker, max_size);
            return;
        }

        // Never open GStreamer `MediaFile` pipelines for tiny 20px custom emojis
        // (avoids FD exhaustion in emoji pickers and long chats).
        let text = if !sticker.emoji.is_empty() {
            sticker.emoji
        } else {
            self.imp().fallback_emoji.borrow().clone()
        };
        if !text.is_empty() {
            self.show_emoji_text(&text);
        }
    }

    fn apply_repainting(&self, sticker: &tdlib::types::Sticker) {
        match &sticker.full_type {
            tdlib::enums::StickerFullType::CustomEmoji(data) if data.needs_repainting => {
                self.add_css_class("needs-repainting");
            }
            _ => {
                self.remove_css_class("needs-repainting");
            }
        }
    }

    fn set_tooltip_from_sticker(&self, sticker: &tdlib::types::Sticker) {
        if !sticker.emoji.is_empty() {
            self.set_tooltip_text(Some(&sticker.emoji));
        }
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

    fn show_emoji_text(&self, text: &str) {
        let imp = self.imp();
        let existing_label = imp
            .child
            .borrow()
            .as_ref()
            .and_then(|w| w.downcast_ref::<gtk::Label>().cloned());

        let size = imp.size.get();
        if let Some(label) = existing_label {
            label.set_text(text);
            apply_small_emoji_attrs(&label, size);
        } else {
            let label = gtk::Label::new(Some(text));
            label.set_halign(gtk::Align::Center);
            label.set_valign(gtk::Align::Center);
            label.set_can_focus(false);
            label.set_can_target(false);
            apply_small_emoji_attrs(&label, size);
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

mod badge_imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::EmojiStatusBadge)]
    pub(crate) struct EmojiStatusBadge {
        pub(super) icon: RefCell<Option<super::CustomEmojiIcon>>,

        #[property(get, set = Self::set_size, default = DEFAULT_ICON_SIZE)]
        pub(super) size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmojiStatusBadge {
        const NAME: &'static str = "PaplEmojiStatusBadge";
        type Type = super::EmojiStatusBadge;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("customemojiicon");
        }
    }

    impl ObjectImpl for EmojiStatusBadge {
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
            if self.size.get() <= 0 {
                self.size.set(DEFAULT_ICON_SIZE);
            }
            let obj = self.obj();
            let icon = super::CustomEmojiIcon::with_size(self.size.get());
            icon.set_parent(&*obj);
            self.icon.replace(Some(icon));
            obj.set_visible(false);
        }

        fn dispose(&self) {
            if let Some(icon) = self.icon.take() {
                icon.unparent();
            }
        }
    }

    impl WidgetImpl for EmojiStatusBadge {}

    #[allow(dead_code)]
impl EmojiStatusBadge {
        fn set_size(&self, size: i32) {
            let size = size.max(12);
            self.size.set(size);
            let icon = self.icon.borrow().clone();
            if let Some(icon) = icon {
                icon.set_size(size);
            }
        }
    }
}

glib::wrapper! {
    /// Badge widget displaying a user's or chat's `tdlib::types::EmojiStatus` at 20x20px.
    pub(crate) struct EmojiStatusBadge(ObjectSubclass<badge_imp::EmojiStatusBadge>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

#[allow(dead_code)]
impl EmojiStatusBadge {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn with_size(size: i32) -> Self {
        glib::Object::builder()
            .property("size", size.max(12))
            .build()
    }

    pub(crate) fn clear(&self) {
        let icon = self.imp().icon.borrow().clone();
        if let Some(icon) = icon {
            icon.clear();
        }
        self.set_tooltip_text(None);
        self.set_visible(false);
    }

    pub(crate) fn pause_animation(&self) {
        let icon = self.imp().icon.borrow().clone();
        if let Some(icon) = icon {
            icon.pause_animation();
        }
    }

    pub(crate) fn set_emoji_status(
        &self,
        status: Option<&tdlib::types::EmojiStatus>,
        session: &model::ClientStateSession,
    ) {
        let Some(status) = status else {
            self.clear();
            return;
        };

        if status.expiration_date > 0 {
            let now = glib::DateTime::now_utc()
                .map(|dt| dt.to_unix())
                .unwrap_or(0);
            if status.expiration_date as i64 <= now {
                self.clear();
                return;
            }
        }

        let (custom_emoji_id, tooltip) = match &status.r#type {
            tdlib::enums::EmojiStatusType::CustomEmoji(data) => (data.custom_emoji_id, None),
            tdlib::enums::EmojiStatusType::UpgradedGift(data) => {
                (data.model_custom_emoji_id, Some(data.gift_title.clone()))
            }
        };

        if custom_emoji_id == 0 {
            self.clear();
            return;
        }

        let icon = self.imp().icon.borrow().clone();
        if let Some(icon) = icon {
            icon.set_custom_emoji(custom_emoji_id, session, None);
        }
        if let Some(tooltip) = tooltip {
            self.set_tooltip_text(Some(&tooltip));
        }
        self.set_visible(true);
    }

    pub(crate) fn set_custom_emoji_id(
        &self,
        custom_emoji_id: i64,
        session: &model::ClientStateSession,
    ) {
        if custom_emoji_id == 0 {
            self.clear();
            return;
        }
        let icon = self.imp().icon.borrow().clone();
        if let Some(icon) = icon {
            icon.set_custom_emoji(custom_emoji_id, session, None);
        }
        self.set_visible(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_emoji_cache_refreshes_recency_on_get() {
        let mut cache = CustomEmojiCacheState::<i32>::with_max_cached(2);
        cache.insert_sticker(1, 100);
        cache.insert_sticker(2, 200);

        // Touch id 1 so id 2 becomes LRU
        assert_eq!(cache.get_sticker(1), Some(100));

        // Insert id 3: should evict id 2 (LRU), keeping hot id 1
        cache.insert_sticker(3, 300);
        assert_eq!(cache.get_sticker(2), None);
        assert_eq!(cache.get_sticker(1), Some(100));
        assert_eq!(cache.get_sticker(3), Some(300));
    }
}
