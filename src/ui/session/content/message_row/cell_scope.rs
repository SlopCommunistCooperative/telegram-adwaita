use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::services::texture_cache;
use crate::utils;

/// RAII scope for recycled `GtkListView` / `GtkGridView` cell widgets.
///
/// Tracks per-bind signal handlers, one-shot timers, `gtk::ExpressionWatch`es,
/// and monotonic generation tokens so `unbind()` and `Drop` cleanly detach all
/// resources and invalidate in-flight async work.
#[derive(Clone, Debug, Default)]
pub(crate) struct CellScope {
    inner: Rc<RefCell<CellScopeInner>>,
}

#[derive(Debug, Default)]
struct CellScopeInner {
    generation: u64,
    thumb_generation: u64,
    signals: Vec<(glib::WeakRef<glib::Object>, glib::SignalHandlerId)>,
    named_signals: HashMap<&'static str, (glib::WeakRef<glib::Object>, glib::SignalHandlerId)>,
    named_timers: HashMap<&'static str, glib::SourceId>,
    watches: Vec<gtk::ExpressionWatch>,
}

impl Drop for CellScopeInner {
    fn drop(&mut self) {
        self.clear_resources();
    }
}

impl CellScopeInner {
    fn clear_resources(&mut self) {
        for (weak, id) in self.signals.drain(..) {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        for (_, (weak, id)) in self.named_signals.drain() {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        for (_, source_id) in self.named_timers.drain() {
            source_id.remove();
        }
        while let Some(watch) = self.watches.pop() {
            watch.unwatch();
        }
    }
}

impl CellScope {
    pub(crate) fn generation(&self) -> u64 {
        self.inner.borrow().generation
    }

    pub(crate) fn bump_generation(&self) -> u64 {
        let mut inner = self.inner.borrow_mut();
        inner.generation = inner.generation.wrapping_add(1);
        inner.generation
    }

    pub(crate) fn is_current(&self, gen: u64) -> bool {
        self.inner.borrow().generation == gen
    }

    pub(crate) fn bump_thumb_generation(&self) -> u64 {
        let mut inner = self.inner.borrow_mut();
        inner.thumb_generation = inner.thumb_generation.wrapping_add(1);
        inner.thumb_generation
    }

    pub(crate) fn is_thumb_current(&self, gen: u64) -> bool {
        self.inner.borrow().thumb_generation == gen
    }

    /// Registers a signal handler to be disconnected on `unbind()` or drop.
    pub(crate) fn track_signal<O: IsA<glib::Object>>(
        &self,
        target: &O,
        id: glib::SignalHandlerId,
    ) {
        let weak = target.upcast_ref::<glib::Object>().downgrade();
        self.inner.borrow_mut().signals.push((weak, id));
    }

    /// Replaces any previously tracked signal under `key`, disconnecting the old one first.
    pub(crate) fn set_signal<O: IsA<glib::Object>>(
        &self,
        key: &'static str,
        target: &O,
        id: glib::SignalHandlerId,
    ) {
        let weak = target.upcast_ref::<glib::Object>().downgrade();
        let prev = self
            .inner
            .borrow_mut()
            .named_signals
            .insert(key, (weak, id));
        if let Some((old_weak, old_id)) = prev {
            if let Some(obj) = old_weak.upgrade() {
                obj.disconnect(old_id);
            }
        }
    }

    /// Disconnects and removes the signal tracked under `key`, if any.
    pub(crate) fn clear_signal(&self, key: &'static str) {
        let prev = self.inner.borrow_mut().named_signals.remove(key);
        if let Some((weak, id)) = prev {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
    }

    pub(crate) fn has_timer(&self, key: &'static str) -> bool {
        self.inner.borrow().named_timers.contains_key(key)
    }

    /// Schedules a one-shot timer under `key`, replacing any pending timer with the same key.
    pub(crate) fn schedule_once<F>(&self, key: &'static str, delay: Duration, f: F)
    where
        F: FnOnce() + 'static,
    {
        self.clear_timer(key);
        let weak_inner = Rc::downgrade(&self.inner);
        let source_id = glib::timeout_add_local_once(delay, move || {
            if let Some(inner) = weak_inner.upgrade() {
                inner.borrow_mut().named_timers.remove(key);
            }
            f();
        });
        self.inner
            .borrow_mut()
            .named_timers
            .insert(key, source_id);
    }

    /// Cancels a pending timer under `key`, if any.
    pub(crate) fn clear_timer(&self, key: &'static str) {
        if let Some(source_id) = self.inner.borrow_mut().named_timers.remove(key) {
            source_id.remove();
        }
    }

    /// Tracks an `ExpressionWatch` to be unwatched on `unbind()` or drop.
    #[allow(dead_code)]
    pub(crate) fn track_watch(&self, watch: gtk::ExpressionWatch) {
        self.inner.borrow_mut().watches.push(watch);
    }

    /// Detaches all tracked signals, timers, and watches, and bumps both
    /// generation tokens so any in-flight async tasks become no-ops.
    pub(crate) fn unbind(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.generation = inner.generation.wrapping_add(1);
        inner.thumb_generation = inner.thumb_generation.wrapping_add(1);
        inner.clear_resources();
    }
}

pub(crate) fn is_image_thumbnail_format(format: &tdlib::enums::ThumbnailFormat) -> bool {
    matches!(
        format,
        tdlib::enums::ThumbnailFormat::Jpeg
            | tdlib::enums::ThumbnailFormat::Png
            | tdlib::enums::ThumbnailFormat::Webp
    )
}

/// Shared thumbnail/minithumbnail loader for recycled media cells.
///
/// Invokes `on_texture(texture, is_full_thumbnail)` immediately on cache hit or
/// minithumbnail decode, and asynchronously after downloading/decoding if needed
/// (guarded by `scope`'s thumbnail generation token).
pub(crate) fn load_thumbnail_preview<F>(
    scope: &CellScope,
    minithumbnail: Option<tdlib::types::Minithumbnail>,
    thumbnail: Option<tdlib::types::Thumbnail>,
    max_size: u32,
    session: &model::ClientStateSession,
    on_texture: F,
) where
    F: Fn(Option<gdk::Texture>, bool) + 'static,
{
    let thumb_gen = scope.bump_thumb_generation();
    let on_texture = Rc::new(on_texture);

    if let Some(ref thumb) = thumbnail {
        if is_image_thumbnail_format(&thumb.format) {
            if let Some(tex) = texture_cache::get_cached_file(thumb.file.id, max_size) {
                on_texture(Some(tex), true);
                return;
            }
        }
    }

    let full_loaded = Rc::new(std::cell::Cell::new(false));
    let mut deferred_mini: Option<String> = None;
    let cached_mini = minithumbnail
        .as_ref()
        .and_then(|m| texture_cache::get_cached_minithumbnail(&m.data));
    if let Some(mini) = cached_mini {
        on_texture(Some(mini), false);
    } else {
        on_texture(None, false);
        if let Some(mini) = minithumbnail {
            if !mini.data.is_empty() {
                deferred_mini = Some(mini.data);
            }
        }
    }

    let valid_thumb = thumbnail
        .filter(|t| is_image_thumbnail_format(&t.format) && t.file.id != 0);
    if deferred_mini.is_none() && valid_thumb.is_none() {
        return;
    }

    let scope_clone = scope.clone();
    scope.schedule_once(
        "thumb",
        Duration::from_millis(45),
        clone!(
            #[weak]
            session,
            move || {
                if !scope_clone.is_thumb_current(thumb_gen) {
                    return;
                }

                if let Some(data) = deferred_mini {
                    let scope_mini = scope_clone.clone();
                    let on_texture_mini = Rc::clone(&on_texture);
                    let full_loaded_mini = Rc::clone(&full_loaded);
                    utils::spawn(async move {
                        if let Some(tex) = texture_cache::load_minithumbnail_async(data).await {
                            if scope_mini.is_thumb_current(thumb_gen) && !full_loaded_mini.get() {
                                on_texture_mini(Some(tex), false);
                            }
                        }
                    });
                }

                let Some(thumb) = valid_thumb else {
                    return;
                };
                let thumb_file_id = thumb.file.id;
                let scope_thumb = scope_clone.clone();

                if thumb.file.local.is_downloading_completed && !thumb.file.local.path.is_empty() {
                    let path = thumb.file.local.path;
                    utils::spawn(async move {
                        if let Some(tex) =
                            texture_cache::load_file_texture(thumb_file_id, path, max_size).await
                        {
                            if scope_thumb.is_thumb_current(thumb_gen) {
                                full_loaded.set(true);
                                on_texture(Some(tex), true);
                            }
                        }
                    });
                } else {
                    utils::spawn(clone!(
                        #[weak]
                        session,
                        async move {
                            if let Ok(file) = session.download_file(thumb_file_id).await {
                                if !scope_thumb.is_thumb_current(thumb_gen) {
                                    return;
                                }
                                if let Some(tex) = texture_cache::load_file_texture(
                                    thumb_file_id,
                                    file.local.path,
                                    max_size,
                                )
                                .await
                                {
                                    if scope_thumb.is_thumb_current(thumb_gen) {
                                        full_loaded.set(true);
                                        on_texture(Some(tex), true);
                                    }
                                }
                            }
                        }
                    ));
                }
            }
        ),
    );
}
