use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use async_channel::{bounded, Sender};
use flate2::read::GzDecoder;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use thiserror::Error;
use tlottie::{CPURenderer, ChannelOrder, Composition, Limits, ParseOptions, RenderOptions};

use crate::services::texture_cache::ByteBoundedLru;
use crate::utils;

/// Hard upper bound on decompressed `.tgs` Lottie JSON payload (4 MiB) to guard
/// against malformed gzip bombs.
const MAX_DECOMPRESSED_TGS_BYTES: usize = 4 * 1024 * 1024;

/// Maximum render dimension in pixels on either axis.
const MAX_RENDER_DIMENSION: u32 = 512;

/// Memory budget for parsed `tlottie::Composition` ASTs (24 MiB).
const ANIMATION_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;

/// Dedicated memory budget for frame-0 textures so static/resting frames are
/// never evicted by mid-loop animation frames (48 MiB).
const FIRST_FRAME_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;

/// Memory budget for intermediate animated frame textures (36 MiB).
const ANIM_FRAME_CACHE_MAX_BYTES: usize = 36 * 1024 * 1024;

/// Maximum size of a single animated intermediate frame eligible for the shared
/// frame LRU (2 MiB, covering 512x512 HiDPI RGBA8 frames). Frame 0 is always
/// cached regardless.
const MAX_CACHED_ANIM_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// Number of dedicated background rasterization worker threads.
const RENDER_WORKER_COUNT: usize = 2;

/// Per-worker bounded request queue size to prevent unbounded backlog while scrolling.
const RENDER_QUEUE_CAPACITY: usize = 64;

/// Maximum cached `CPURenderer` scratch instances retained per worker thread.
const WORKER_RENDERER_CACHE_LIMIT: usize = 16;

/// Caps on simultaneously animating TGS widgets to keep CPU usage bounded.
const MAX_ACTIVE_STICKER_TGS: usize = 12;
const MAX_ACTIVE_EMOJI_TGS: usize = 24;

static NEXT_ANIMATION_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_STICKER_TGS: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_EMOJI_TGS: AtomicUsize = AtomicUsize::new(0);

#[derive(Error, Debug)]
pub(crate) enum TgsError {
    #[error("I/O error reading TGS file: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid TGS gzip stream: {0}")]
    InvalidGzip(String),
    #[error("Decompressed TGS JSON exceeds safety limit ({MAX_DECOMPRESSED_TGS_BYTES} bytes)")]
    DecompressedTooLarge,
    #[error("Failed to parse Lottie JSON: {0}")]
    Parse(String),
    #[error("Failed to rasterize Lottie frame: {0}")]
    Render(String),
    #[error("Invalid target render dimensions: {0}x{1}")]
    InvalidDimensions(u32, u32),
    #[error("TGS background task cancelled")]
    Cancelled,
}

/// Slot category for bounding simultaneous animated TGS playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TgsSlotKind {
    Sticker,
    CustomEmoji,
}

impl TgsSlotKind {
    fn counter(self) -> (&'static AtomicUsize, usize) {
        match self {
            Self::Sticker => (&ACTIVE_STICKER_TGS, MAX_ACTIVE_STICKER_TGS),
            Self::CustomEmoji => (&ACTIVE_EMOJI_TGS, MAX_ACTIVE_EMOJI_TGS),
        }
    }

    fn has_available_slot(self) -> bool {
        let (counter, limit) = self.counter();
        counter.load(Ordering::Acquire) < limit
    }
}

type SlotWaiter = Box<dyn FnOnce() -> bool>;

#[derive(Default)]
struct SlotWaiterQueue {
    sticker_waiters: VecDeque<SlotWaiter>,
    emoji_waiters: VecDeque<SlotWaiter>,
    sticker_wakeup_scheduled: bool,
    emoji_wakeup_scheduled: bool,
}

impl SlotWaiterQueue {
    fn queue_and_flag(&mut self, kind: TgsSlotKind) -> (&mut VecDeque<SlotWaiter>, &mut bool) {
        match kind {
            TgsSlotKind::Sticker => (&mut self.sticker_waiters, &mut self.sticker_wakeup_scheduled),
            TgsSlotKind::CustomEmoji => (&mut self.emoji_waiters, &mut self.emoji_wakeup_scheduled),
        }
    }
}

thread_local! {
    static TGS_SLOT_WAITERS: RefCell<SlotWaiterQueue> = RefCell::new(SlotWaiterQueue::default());
}

fn enqueue_slot_waiter(kind: TgsSlotKind, waiter: SlotWaiter) {
    TGS_SLOT_WAITERS.with(|q| {
        let mut q = q.borrow_mut();
        let (waiters, _) = q.queue_and_flag(kind);
        waiters.push_back(waiter);
    });
    if kind.has_available_slot() {
        schedule_slot_wakeup(kind);
    }
}

fn push_front_slot_waiter(kind: TgsSlotKind, waiter: SlotWaiter) {
    TGS_SLOT_WAITERS.with(|q| {
        let mut q = q.borrow_mut();
        let (waiters, _) = q.queue_and_flag(kind);
        waiters.push_front(waiter);
    });
}

fn schedule_slot_wakeup(kind: TgsSlotKind) {
    let should_schedule = TGS_SLOT_WAITERS.with(|q| {
        let mut q = q.borrow_mut();
        let (waiters, scheduled) = q.queue_and_flag(kind);
        if waiters.is_empty() || *scheduled {
            false
        } else {
            *scheduled = true;
            true
        }
    });
    if should_schedule {
        glib::MainContext::ref_thread_default().spawn_local_with_priority(
            glib::Priority::DEFAULT_IDLE,
            async move {
                drain_slot_waiters(kind);
            },
        );
    }
}

fn drain_slot_waiters(kind: TgsSlotKind) {
    TGS_SLOT_WAITERS.with(|q| {
        let mut q = q.borrow_mut();
        let (_, scheduled) = q.queue_and_flag(kind);
        *scheduled = false;
    });

    loop {
        if !kind.has_available_slot() {
            break;
        }
        let next = TGS_SLOT_WAITERS.with(|q| {
            let mut q = q.borrow_mut();
            let (waiters, _) = q.queue_and_flag(kind);
            waiters.pop_front()
        });
        let Some(waiter) = next else {
            break;
        };
        let _ = waiter();
    }
}

/// RAII guard for an active TGS playback slot. Automatically releases the slot on drop.
#[derive(Debug)]
pub(crate) struct TgsPlaybackSlot {
    kind: TgsSlotKind,
}

impl TgsPlaybackSlot {
    pub(crate) fn try_acquire(kind: TgsSlotKind) -> Option<Self> {
        let (counter, limit) = kind.counter();
        let mut current = counter.load(Ordering::Relaxed);
        while current < limit {
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self { kind }),
                Err(actual) => current = actual,
            }
        }
        None
    }
}

impl Drop for TgsPlaybackSlot {
    fn drop(&mut self) {
        let (counter, _) = self.kind.counter();
        let _ = counter.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
            cur.checked_sub(1)
        });
        schedule_slot_wakeup(self.kind);
    }
}

/// Decompresses a gzip-encoded `.tgs` payload into raw Lottie JSON bytes with a
/// hard size cap to prevent memory exhaustion on malformed inputs.
pub(crate) fn decompress_tgs_bytes(compressed: &[u8]) -> Result<Vec<u8>, TgsError> {
    if compressed.len() < 2 || compressed[0] != 0x1f || compressed[1] != 0x8b {
        return Err(TgsError::InvalidGzip(
            "missing gzip magic header (0x1f 0x8b)".to_string(),
        ));
    }

    let decoder = GzDecoder::new(compressed);
    let mut limited = decoder.take((MAX_DECOMPRESSED_TGS_BYTES as u64) + 1);
    let mut json = Vec::new();
    limited
        .read_to_end(&mut json)
        .map_err(|e| TgsError::InvalidGzip(e.to_string()))?;

    if json.len() > MAX_DECOMPRESSED_TGS_BYTES {
        return Err(TgsError::DecompressedTooLarge);
    }
    if json.is_empty() {
        return Err(TgsError::InvalidGzip(
            "empty decompressed Lottie payload".to_string(),
        ));
    }

    Ok(json)
}

/// Premultiplied RGBA8 pixel buffer produced by pure-Rust Lottie rasterization.
#[derive(Clone, Debug)]
pub(crate) struct TgsFramePixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Premultiplied RGBA8 bytes (`width * height * 4`), row-major.
    pub(crate) rgba: Vec<u8>,
}

impl TgsFramePixels {
    pub(crate) fn into_memory_texture(self) -> gdk::MemoryTexture {
        let stride = (self.width as usize) * 4;
        let bytes = glib::Bytes::from_owned(self.rgba);
        gdk::MemoryTexture::new(
            self.width as i32,
            self.height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &bytes,
            stride,
        )
    }
}

/// Immutable, thread-safe parsed TGS/Lottie animation backed by `tlottie`.
#[derive(Debug)]
pub(crate) struct TgsAnimation {
    id: u64,
    composition: Arc<Composition>,
    estimated_bytes: usize,
}

impl TgsAnimation {
    /// Parses a Lottie animation from uncompressed JSON bytes.
    pub(crate) fn from_lottie_json(json: &[u8]) -> Result<Self, TgsError> {
        let options = ParseOptions {
            channel_order: ChannelOrder::Rgba,
            ..Default::default()
        };
        let composition = Composition::parse_with_options(json, &Limits::default(), &options)
            .map_err(|e| TgsError::Parse(e.to_string()))?;
        let id = NEXT_ANIMATION_ID.fetch_add(1, Ordering::Relaxed);
        let estimated_bytes = json.len().saturating_mul(3).max(8 * 1024);

        Ok(Self {
            id,
            composition: Arc::new(composition),
            estimated_bytes,
        })
    }

    /// Decompresses and parses a gzip-compressed `.tgs` byte slice.
    pub(crate) fn from_tgs_bytes(bytes: &[u8]) -> Result<Self, TgsError> {
        let json = decompress_tgs_bytes(bytes)?;
        Self::from_lottie_json(&json)
    }

    /// Reads, decompresses, and parses a `.tgs` file from disk.
    pub(crate) fn from_tgs_file(path: impl AsRef<Path>) -> Result<Self, TgsError> {
        let bytes = std::fs::read(path)?;
        Self::from_tgs_bytes(&bytes)
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn width(&self) -> u32 {
        self.composition.width.max(1)
    }

    pub(crate) fn height(&self) -> u32 {
        self.composition.height.max(1)
    }

    /// Sanitized playback frame rate in frames per second (`1.0..=60.0`).
    pub(crate) fn frame_rate(&self) -> f32 {
        let fps = self.composition.frame_rate;
        if fps.is_finite() && fps > 0.0 {
            fps.clamp(1.0, 60.0)
        } else {
            30.0
        }
    }

    /// Total number of playable frames (always >= 1).
    pub(crate) fn frame_count(&self) -> u32 {
        self.composition.frame_count().max(1)
    }

    /// Returns `true` when the animation has only a single frame or was proven
    /// static during parsing.
    pub(crate) fn is_static(&self) -> bool {
        self.composition.is_static() || self.frame_count() <= 1
    }

    /// Computes aspect-preserving render dimensions whose longer side equals
    /// `max_size.clamp(1, MAX_RENDER_DIMENSION)`.
    pub(crate) fn scaled_dimensions(&self, max_size: u32) -> (u32, u32) {
        let max_size = max_size.clamp(1, MAX_RENDER_DIMENSION);
        let cw = self.width();
        let ch = self.height();
        if cw >= ch {
            let h = ((max_size as f64) * (ch as f64) / (cw as f64))
                .round()
                .max(1.0) as u32;
            (max_size, h.min(max_size))
        } else {
            let w = ((max_size as f64) * (cw as f64) / (ch as f64))
                .round()
                .max(1.0) as u32;
            (w.min(max_size), max_size)
        }
    }

    /// Synchronously rasterizes a single frame into a premultiplied RGBA8 buffer.
    /// Intended for background threads and unit tests (never call on the GTK main thread).
    #[allow(dead_code)]
    pub(crate) fn render_frame_rgba(
        &self,
        frame_index: f32,
        width: u32,
        height: u32,
    ) -> Result<TgsFramePixels, TgsError> {
        let mut renderer = CPURenderer::from_shared(Arc::clone(&self.composition));
        let mut scratch = Vec::new();
        render_with_renderer(&mut renderer, &mut scratch, frame_index, width, height)
    }
}

fn render_with_renderer(
    renderer: &mut CPURenderer,
    scratch: &mut Vec<u32>,
    frame_index: f32,
    width: u32,
    height: u32,
) -> Result<TgsFramePixels, TgsError> {
    if width == 0 || height == 0 || width > MAX_RENDER_DIMENSION || height > MAX_RENDER_DIMENSION {
        return Err(TgsError::InvalidDimensions(width, height));
    }

    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or(TgsError::InvalidDimensions(width, height))?;
    scratch.resize(pixel_count, 0);

    renderer
        .render(
            frame_index,
            &mut scratch[..pixel_count],
            width,
            height,
            RenderOptions::default(),
        )
        .map_err(|e| TgsError::Render(e.to_string()))?;

    // `ChannelOrder::Rgba` writes `0xAABBGGRR` words -> `[R, G, B, A]` in little-endian bytes.
    let byte_len = pixel_count * 4;
    let mut rgba = Vec::with_capacity(byte_len);
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `scratch` has at least `pixel_count` initialized `u32` words
        // (resized above), `u32` has no padding, and `u8` has alignment 1.
        let src =
            unsafe { std::slice::from_raw_parts(scratch.as_ptr() as *const u8, byte_len) };
        rgba.extend_from_slice(src);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for &px in &scratch[..pixel_count] {
            rgba.extend_from_slice(&px.to_le_bytes());
        }
    }

    Ok(TgsFramePixels {
        width,
        height,
        rgba,
    })
}

/// Computes the target integer frame index for a given elapsed time in microseconds.
///
/// Returns `None` once a non-looped animation has reached the end of its timeline.
pub(crate) fn compute_playback_frame(
    elapsed_us: i64,
    frame_rate: f32,
    frame_count: u32,
    max_fps: f32,
    looped: bool,
) -> Option<u32> {
    let frame_count = frame_count.max(1);
    if frame_count <= 1 {
        return Some(0);
    }

    let fps = if frame_rate.is_finite() && frame_rate > 0.0 {
        frame_rate.clamp(1.0, 60.0)
    } else {
        30.0
    };
    let elapsed_secs = (elapsed_us.max(0) as f64) / 1_000_000.0;
    let raw_frame = (elapsed_secs * (fps as f64)).floor() as u64;

    let frame = if looped {
        (raw_frame % (frame_count as u64)) as u32
    } else if raw_frame >= (frame_count as u64) {
        return None;
    } else {
        raw_frame as u32
    };

    if max_fps.is_finite() && max_fps > 0.0 && fps > max_fps {
        let step = (fps / max_fps).round().max(1.0) as u32;
        Some((frame / step) * step)
    } else {
        Some(frame)
    }
}

// ---------------------------------------------------------------------------
// Dedicated background rasterization worker pool (zero main-thread blocking)
// ---------------------------------------------------------------------------

struct RenderJob {
    animation: Arc<TgsAnimation>,
    frame_idx: u32,
    width: u32,
    height: u32,
    reply: Sender<Result<gdk::MemoryTexture, String>>,
}

struct WorkerRendererCache {
    entries: HashMap<u64, CPURenderer>,
    order: VecDeque<u64>,
    scratch: Vec<u32>,
}

impl WorkerRendererCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            scratch: Vec::new(),
        }
    }

    fn render(
        &mut self,
        animation: &Arc<TgsAnimation>,
        frame_idx: u32,
        width: u32,
        height: u32,
    ) -> Result<TgsFramePixels, TgsError> {
        let anim_id = animation.id();
        if !self.entries.contains_key(&anim_id) {
            if self.order.len() >= WORKER_RENDERER_CACHE_LIMIT {
                if let Some(evicted) = self.order.pop_front() {
                    self.entries.remove(&evicted);
                }
            }
            self.order.push_back(anim_id);
            self.entries.insert(
                anim_id,
                CPURenderer::from_shared(Arc::clone(&animation.composition)),
            );
        }

        let renderer = self
            .entries
            .get_mut(&anim_id)
            .expect("renderer inserted above");
        render_with_renderer(renderer, &mut self.scratch, frame_idx as f32, width, height)
    }
}

struct TgsWorkerPool {
    shards: Vec<Sender<RenderJob>>,
}

impl TgsWorkerPool {
    fn global() -> &'static Self {
        static POOL: OnceLock<TgsWorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let mut shards = Vec::with_capacity(RENDER_WORKER_COUNT);
            for worker_idx in 0..RENDER_WORKER_COUNT {
                let (tx, rx) = bounded::<RenderJob>(RENDER_QUEUE_CAPACITY);
                let _ = std::thread::Builder::new()
                    .name(format!("tgs-render-{worker_idx}"))
                    .spawn(move || {
                        let mut cache = WorkerRendererCache::new();
                        while let Ok(job) = rx.recv_blocking() {
                            if job.reply.is_closed() {
                                continue;
                            }
                            let result = cache
                                .render(&job.animation, job.frame_idx, job.width, job.height)
                                .map(TgsFramePixels::into_memory_texture)
                                .map_err(|e| e.to_string());
                            let _ = job.reply.try_send(result);
                        }
                    });
                shards.push(tx);
            }
            Self { shards }
        })
    }

    async fn render_texture(
        &self,
        animation: Arc<TgsAnimation>,
        frame_idx: u32,
        width: u32,
        height: u32,
    ) -> Result<gdk::MemoryTexture, TgsError> {
        let shard_idx = (animation.id() as usize) % self.shards.len();
        let (reply_tx, reply_rx) = bounded(1);
        let job = RenderJob {
            animation,
            frame_idx,
            width,
            height,
            reply: reply_tx,
        };

        self.shards[shard_idx]
            .send(job)
            .await
            .map_err(|_| TgsError::Cancelled)?;

        match reply_rx.recv().await {
            Ok(Ok(tex)) => Ok(tex),
            Ok(Err(msg)) => Err(TgsError::Render(msg)),
            Err(_) => Err(TgsError::Cancelled),
        }
    }
}

// ---------------------------------------------------------------------------
// Main-thread LRU caches for parsed animations and rendered frame textures
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum AnimCacheKey {
    FileId(i32),
    Path(String),
}

impl AnimCacheKey {
    fn from_file(file_id: i32, path: &str) -> Self {
        if file_id != 0 {
            Self::FileId(file_id)
        } else {
            Self::Path(path.to_string())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FrameCacheKey {
    file_id: i32,
    max_size: u32,
    frame_idx: u32,
}

type AnimInFlightWaiters = Vec<Sender<Result<Arc<TgsAnimation>, String>>>;

struct TgsCacheState {
    animations: ByteBoundedLru<AnimCacheKey, Arc<TgsAnimation>>,
    anim_in_flight: HashMap<AnimCacheKey, AnimInFlightWaiters>,
    first_frames: ByteBoundedLru<(i32, u32), gdk::Texture>,
    anim_frames: ByteBoundedLru<FrameCacheKey, gdk::Texture>,
    frame_in_flight: HashMap<FrameCacheKey, Vec<Sender<Result<gdk::Texture, String>>>>,
}

impl Default for TgsCacheState {
    fn default() -> Self {
        Self {
            animations: ByteBoundedLru::new(ANIMATION_CACHE_MAX_BYTES),
            anim_in_flight: HashMap::new(),
            first_frames: ByteBoundedLru::new(FIRST_FRAME_CACHE_MAX_BYTES),
            anim_frames: ByteBoundedLru::new(ANIM_FRAME_CACHE_MAX_BYTES),
            frame_in_flight: HashMap::new(),
        }
    }
}

thread_local! {
    static TGS_CACHE: RefCell<TgsCacheState> = RefCell::new(TgsCacheState::default());
}

fn estimate_texture_bytes(texture: &gdk::Texture) -> usize {
    (texture.width().max(1) as usize) * (texture.height().max(1) as usize) * 4
}

/// Fast synchronous lookup for an already-parsed `TgsAnimation`.
pub(crate) fn get_cached_animation(file_id: i32) -> Option<Arc<TgsAnimation>> {
    if file_id == 0 {
        return None;
    }
    let key = AnimCacheKey::FileId(file_id);
    TGS_CACHE.with(|cache| cache.borrow_mut().animations.get(&key).cloned())
}

/// Fast synchronous lookup for a cached rendered TGS frame texture.
pub(crate) fn get_cached_frame(
    file_id: i32,
    max_size: u32,
    frame_idx: u32,
) -> Option<gdk::Texture> {
    if file_id == 0 {
        return None;
    }
    TGS_CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if frame_idx == 0 {
            if let Some(tex) = state.first_frames.get(&(file_id, max_size)) {
                return Some(tex.clone());
            }
        }
        let key = FrameCacheKey {
            file_id,
            max_size,
            frame_idx,
        };
        state.anim_frames.get(&key).cloned()
    })
}

/// Loads and parses a `.tgs` file on a background thread (`gio::spawn_blocking`),
/// deduplicating concurrent callers and caching the parsed `Arc<TgsAnimation>`.
pub(crate) async fn load_animation(
    file_id: i32,
    path: String,
) -> Result<Arc<TgsAnimation>, TgsError> {
    if path.is_empty() {
        return Err(TgsError::InvalidGzip("empty TGS file path".to_string()));
    }

    let key = AnimCacheKey::from_file(file_id, &path);

    let pending = TGS_CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if let Some(anim) = state.animations.get(&key) {
            return Ok(anim.clone());
        }

        let (tx, rx) = bounded(1);
        if let Some(waiters) = state.anim_in_flight.get_mut(&key) {
            waiters.push(tx);
            return Err(rx);
        }

        state.anim_in_flight.insert(key.clone(), vec![tx]);
        let key_for_task = key.clone();
        utils::spawn(async move {
            let parsed =
                gio::spawn_blocking(move || TgsAnimation::from_tgs_file(&path).map(Arc::new)).await;
            let result = match parsed {
                Ok(Ok(anim)) => Ok(anim),
                Ok(Err(e)) => {
                    log::debug!("Failed to parse TGS file (file_id={file_id}): {e}");
                    Err(e.to_string())
                }
                Err(e) => {
                    log::debug!("TGS parse task join error (file_id={file_id}): {e:?}");
                    Err("TGS parse task cancelled".to_string())
                }
            };

            let waiters = TGS_CACHE.with(|cache| {
                let mut state = cache.borrow_mut();
                if let Ok(ref anim) = result {
                    state
                        .animations
                        .insert(key_for_task.clone(), anim.clone(), anim.estimated_bytes);
                }
                state
                    .anim_in_flight
                    .remove(&key_for_task)
                    .unwrap_or_default()
            });

            for waiter in waiters {
                let _ = waiter.try_send(result.clone());
            }
        });

        Err(rx)
    });

    match pending {
        Ok(anim) => Ok(anim),
        Err(rx) => match rx.recv().await {
            Ok(Ok(anim)) => Ok(anim),
            Ok(Err(msg)) => Err(TgsError::Parse(msg)),
            Err(_) => Err(TgsError::Cancelled),
        },
    }
}

/// Rasterizes a frame of `animation` on the background TGS worker pool,
/// deduplicating concurrent requests and storing the resulting `gdk::Texture`
/// in the bounded LRU cache.
pub(crate) async fn render_frame_texture(
    animation: Arc<TgsAnimation>,
    file_id: i32,
    max_size: u32,
    frame_idx: u32,
) -> Result<gdk::Texture, TgsError> {
    let clamped_frame = frame_idx.min(animation.frame_count().saturating_sub(1));
    let (width, height) = animation.scaled_dimensions(max_size);

    if file_id == 0 {
        let tex = TgsWorkerPool::global()
            .render_texture(animation, clamped_frame, width, height)
            .await?;
        return Ok(tex.upcast());
    }

    if let Some(cached) = get_cached_frame(file_id, max_size, clamped_frame) {
        return Ok(cached);
    }

    let key = FrameCacheKey {
        file_id,
        max_size,
        frame_idx: clamped_frame,
    };

    let pending = TGS_CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if clamped_frame == 0 {
            if let Some(tex) = state.first_frames.get(&(file_id, max_size)) {
                return Ok(tex.clone());
            }
        }
        if let Some(tex) = state.anim_frames.get(&key) {
            return Ok(tex.clone());
        }

        let (tx, rx) = bounded(1);
        if let Some(waiters) = state.frame_in_flight.get_mut(&key) {
            waiters.push(tx);
            return Err(rx);
        }

        state.frame_in_flight.insert(key.clone(), vec![tx]);
        let key_for_task = key.clone();
        utils::spawn(async move {
            let rendered = TgsWorkerPool::global()
                .render_texture(animation, clamped_frame, width, height)
                .await
                .map(|mem| mem.upcast::<gdk::Texture>())
                .map_err(|e| e.to_string());

            let waiters = TGS_CACHE.with(|cache| {
                let mut state = cache.borrow_mut();
                if let Ok(ref tex) = rendered {
                    let bytes = estimate_texture_bytes(tex);
                    if clamped_frame == 0 {
                        state
                            .first_frames
                            .insert((file_id, max_size), tex.clone(), bytes);
                    } else if bytes <= MAX_CACHED_ANIM_FRAME_BYTES {
                        state
                            .anim_frames
                            .insert(key_for_task.clone(), tex.clone(), bytes);
                    }
                }
                state
                    .frame_in_flight
                    .remove(&key_for_task)
                    .unwrap_or_default()
            });

            for waiter in waiters {
                let _ = waiter.try_send(rendered.clone());
            }
        });

        Err(rx)
    });

    match pending {
        Ok(tex) => Ok(tex),
        Err(rx) => match rx.recv().await {
            Ok(Ok(tex)) => Ok(tex),
            Ok(Err(msg)) => Err(TgsError::Render(msg)),
            Err(_) => Err(TgsError::Cancelled),
        },
    }
}

/// Convenience helper: parses a `.tgs` file (cached) and renders frame 0 (cached).
pub(crate) async fn load_first_frame(
    file_id: i32,
    path: String,
    max_size: u32,
) -> Result<(Arc<TgsAnimation>, gdk::Texture), TgsError> {
    let animation = load_animation(file_id, path).await?;
    let texture = render_frame_texture(animation.clone(), file_id, max_size, 0).await?;
    Ok((animation, texture))
}

// ---------------------------------------------------------------------------
// VSync-driven TGS playback controller for GTK widgets
// ---------------------------------------------------------------------------

struct TgsPlayerInner {
    looped: bool,
    manual_play: bool,
    waiting_for_slot: bool,
    active_slot: Option<TgsPlaybackSlot>,
    tick_id: Option<gtk::TickCallbackId>,
    start_time_us: Option<i64>,
    paused_elapsed_us: i64,
    last_shown_frame: Option<u32>,
    in_flight: bool,
    playback_gen: u64,
}

#[allow(clippy::too_many_arguments)]
fn activate_with_slot(
    inner: &Rc<RefCell<TgsPlayerInner>>,
    animation: &Arc<TgsAnimation>,
    file_id: i32,
    max_size: u32,
    max_fps: f32,
    widget: &gtk::Widget,
    manual: bool,
    slot: TgsPlaybackSlot,
    on_frame: Rc<dyn Fn(&gdk::Texture)>,
) {
    {
        let mut state = inner.borrow_mut();
        state.active_slot = Some(slot);
        state.waiting_for_slot = false;
        state.manual_play = manual;
        state.start_time_us = None;
        state.in_flight = false;
        state.playback_gen = state.playback_gen.wrapping_add(1);
    }

    let inner_tick = Rc::clone(inner);
    let animation_tick = Arc::clone(animation);

    let tick_id = widget.add_tick_callback(move |w, frame_clock| {
        if !w.is_mapped() {
            let mut state = inner_tick.borrow_mut();
            state.tick_id = None;
            state.active_slot = None;
            state.waiting_for_slot = false;
            state.start_time_us = None;
            state.in_flight = false;
            state.playback_gen = state.playback_gen.wrapping_add(1);
            return glib::ControlFlow::Break;
        }

        let (frame_idx, should_spawn, gen) = {
            let mut state = inner_tick.borrow_mut();
            if !state.manual_play && !utils::autoplay_animations() {
                state.tick_id = None;
                state.active_slot = None;
                state.waiting_for_slot = false;
                state.start_time_us = None;
                state.in_flight = false;
                state.playback_gen = state.playback_gen.wrapping_add(1);
                return glib::ControlFlow::Break;
            }

            let now_us = frame_clock.frame_time();
            let paused_elapsed_us = state.paused_elapsed_us;
            let start_us = *state
                .start_time_us
                .get_or_insert(now_us - paused_elapsed_us);
            let elapsed_us = (now_us - start_us).max(0);
            state.paused_elapsed_us = elapsed_us;

            let Some(frame_idx) = compute_playback_frame(
                elapsed_us,
                animation_tick.frame_rate(),
                animation_tick.frame_count(),
                max_fps,
                state.looped,
            ) else {
                // Non-looped animation finished.
                state.tick_id = None;
                state.active_slot = None;
                state.waiting_for_slot = false;
                state.start_time_us = None;
                state.paused_elapsed_us = 0;
                state.in_flight = false;
                state.playback_gen = state.playback_gen.wrapping_add(1);
                return glib::ControlFlow::Break;
            };

            if state.last_shown_frame == Some(frame_idx) {
                return glib::ControlFlow::Continue;
            }

            if let Some(cached) = get_cached_frame(file_id, max_size, frame_idx) {
                state.last_shown_frame = Some(frame_idx);
                drop(state);
                on_frame(&cached);
                return glib::ControlFlow::Continue;
            }

            if state.in_flight {
                return glib::ControlFlow::Continue;
            }

            state.in_flight = true;
            (frame_idx, true, state.playback_gen)
        };

        if should_spawn {
            let inner_async = Rc::clone(&inner_tick);
            let anim_async = Arc::clone(&animation_tick);
            let on_frame_async = Rc::clone(&on_frame);
            utils::spawn(async move {
                let rendered =
                    render_frame_texture(anim_async, file_id, max_size, frame_idx).await;
                let apply = {
                    let mut state = inner_async.borrow_mut();
                    state.in_flight = false;
                    if state.playback_gen == gen && state.tick_id.is_some() {
                        if rendered.is_ok() {
                            state.last_shown_frame = Some(frame_idx);
                        }
                        true
                    } else {
                        false
                    }
                };
                if apply {
                    if let Ok(tex) = rendered {
                        on_frame_async(&tex);
                    }
                }
            });
        }

        glib::ControlFlow::Continue
    });

    inner.borrow_mut().tick_id = Some(tick_id);
}

#[allow(clippy::too_many_arguments)]
fn enqueue_player_waiter(
    weak_inner: Weak<RefCell<TgsPlayerInner>>,
    weak_widget: glib::WeakRef<gtk::Widget>,
    animation: Arc<TgsAnimation>,
    file_id: i32,
    max_size: u32,
    max_fps: f32,
    slot_kind: TgsSlotKind,
    expected_gen: u64,
    on_frame: Rc<dyn Fn(&gdk::Texture)>,
    push_front: bool,
) {
    let waiter: SlotWaiter = Box::new(move || {
        let Some(inner) = weak_inner.upgrade() else {
            return false;
        };
        let Some(widget) = weak_widget.upgrade() else {
            let mut state = inner.borrow_mut();
            if state.playback_gen == expected_gen {
                state.waiting_for_slot = false;
            }
            return false;
        };

        let manual_play = {
            let mut state = inner.borrow_mut();
            if state.playback_gen != expected_gen || !state.waiting_for_slot {
                return false;
            }
            if state.tick_id.is_some() || !widget.is_mapped() {
                state.waiting_for_slot = false;
                return false;
            }
            if !state.manual_play && !utils::autoplay_animations() {
                state.waiting_for_slot = false;
                return false;
            }
            state.manual_play
        };

        let Some(slot) = TgsPlaybackSlot::try_acquire(slot_kind) else {
            enqueue_player_waiter(
                Rc::downgrade(&inner),
                widget.downgrade(),
                animation,
                file_id,
                max_size,
                max_fps,
                slot_kind,
                expected_gen,
                on_frame,
                true,
            );
            return false;
        };

        activate_with_slot(
            &inner,
            &animation,
            file_id,
            max_size,
            max_fps,
            &widget,
            manual_play,
            slot,
            on_frame,
        );
        true
    });

    if push_front {
        push_front_slot_waiter(slot_kind, waiter);
    } else {
        enqueue_slot_waiter(slot_kind, waiter);
    }
}

/// Manages VSync-synchronized (`add_tick_callback`), off-main-thread TGS frame
/// playback for a widget, with automatic pause/slot release on drop.
pub(crate) struct TgsPlayer {
    animation: Arc<TgsAnimation>,
    file_id: i32,
    max_size: u32,
    max_fps: f32,
    slot_kind: TgsSlotKind,
    inner: Rc<RefCell<TgsPlayerInner>>,
}

impl TgsPlayer {
    pub(crate) fn new(
        animation: Arc<TgsAnimation>,
        file_id: i32,
        max_size: u32,
        looped: bool,
        max_fps: f32,
        slot_kind: TgsSlotKind,
    ) -> Self {
        Self {
            animation,
            file_id,
            max_size,
            max_fps,
            slot_kind,
            inner: Rc::new(RefCell::new(TgsPlayerInner {
                looped,
                manual_play: false,
                waiting_for_slot: false,
                active_slot: None,
                tick_id: None,
                start_time_us: None,
                paused_elapsed_us: 0,
                last_shown_frame: Some(0),
                in_flight: false,
                playback_gen: 0,
            })),
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.inner.borrow().tick_id.is_some()
    }

    pub(crate) fn set_looped(&self, looped: bool) {
        self.inner.borrow_mut().looped = looped;
    }

    /// Starts (or resumes) tick-driven playback on `widget`.
    ///
    /// Returns `true` if playback started immediately, or `false` if the
    /// animation is static, the widget is unmapped, autoplay is disabled (when
    /// `!manual`), or the global active-player cap is reached (in which case
    /// this player is queued and woken fairly when a slot frees up).
    pub(crate) fn start<W, F>(&self, widget: &W, manual: bool, on_frame: F) -> bool
    where
        W: IsA<gtk::Widget>,
        F: Fn(&gdk::Texture) + 'static,
    {
        if self.animation.is_static() || !widget.is_mapped() {
            return false;
        }
        if !manual && !utils::autoplay_animations() {
            return false;
        }

        {
            let mut state = self.inner.borrow_mut();
            if state.tick_id.is_some() {
                state.manual_play |= manual;
                return true;
            }
        }

        let on_frame: Rc<dyn Fn(&gdk::Texture)> = Rc::new(on_frame);

        if let Some(slot) = TgsPlaybackSlot::try_acquire(self.slot_kind) {
            activate_with_slot(
                &self.inner,
                &self.animation,
                self.file_id,
                self.max_size,
                self.max_fps,
                widget.upcast_ref(),
                manual,
                slot,
                on_frame,
            );
            return true;
        }

        let expected_gen = {
            let mut state = self.inner.borrow_mut();
            state.manual_play |= manual;
            if state.waiting_for_slot {
                return false;
            }
            state.waiting_for_slot = true;
            state.playback_gen = state.playback_gen.wrapping_add(1);
            state.playback_gen
        };

        enqueue_player_waiter(
            Rc::downgrade(&self.inner),
            widget.upcast_ref::<gtk::Widget>().downgrade(),
            Arc::clone(&self.animation),
            self.file_id,
            self.max_size,
            self.max_fps,
            self.slot_kind,
            expected_gen,
            on_frame,
            false,
        );
        false
    }

    /// Pauses playback, removes any active GTK tick callback, and releases the
    /// active playback slot. Safe to call repeatedly.
    pub(crate) fn pause(&self) {
        let tick_id = {
            let mut state = self.inner.borrow_mut();
            state.active_slot = None;
            state.waiting_for_slot = false;
            state.start_time_us = None;
            state.in_flight = false;
            state.manual_play = false;
            state.playback_gen = state.playback_gen.wrapping_add(1);
            state.tick_id.take()
        };
        if let Some(id) = tick_id {
            id.remove();
        }
    }
}

impl std::fmt::Debug for TgsPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TgsPlayer")
            .field("file_id", &self.file_id)
            .field("max_size", &self.max_size)
            .field("max_fps", &self.max_fps)
            .field("slot_kind", &self.slot_kind)
            .field("playing", &self.is_playing())
            .finish()
    }
}

impl Drop for TgsPlayer {
    fn drop(&mut self) {
        self.pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    /// Minimal valid animated Lottie JSON (red circle moving across a 100x100 canvas).
    const MINIMAL_LOTTIE_JSON: &[u8] = br#"{
        "v": "5.5.2",
        "fr": 30,
        "ip": 0,
        "op": 30,
        "w": 100,
        "h": 100,
        "nm": "test_circle",
        "ddd": 0,
        "assets": [],
        "layers": [
            {
                "ddd": 0,
                "ind": 1,
                "ty": 4,
                "nm": "Circle",
                "sr": 1,
                "ks": {
                    "o": { "a": 0, "k": 100 },
                    "r": { "a": 0, "k": 0 },
                    "p": {
                        "a": 1,
                        "k": [
                            { "t": 0, "s": [30, 50, 0], "e": [70, 50, 0] },
                            { "t": 30, "s": [70, 50, 0] }
                        ]
                    },
                    "a": { "a": 0, "k": [0, 0, 0] },
                    "s": { "a": 0, "k": [100, 100, 100] }
                },
                "ao": 0,
                "shapes": [
                    {
                        "ty": "el",
                        "p": { "a": 0, "k": [0, 0] },
                        "s": { "a": 0, "k": [50, 50] },
                        "nm": "Ellipse"
                    },
                    {
                        "ty": "fl",
                        "c": { "a": 0, "k": [1, 0.2, 0.1, 1] },
                        "o": { "a": 0, "k": 100 },
                        "r": 1,
                        "nm": "Fill"
                    }
                ],
                "ip": 0,
                "op": 30,
                "st": 0
            }
        ]
    }"#;

    fn gzip_bytes(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn decompress_tgs_handles_valid_and_invalid_inputs_without_panicking() {
        let compressed = gzip_bytes(MINIMAL_LOTTIE_JSON);
        let decompressed = decompress_tgs_bytes(&compressed).expect("valid gzip should decompress");
        assert_eq!(decompressed, MINIMAL_LOTTIE_JSON);

        // Empty input
        assert!(matches!(
            decompress_tgs_bytes(&[]),
            Err(TgsError::InvalidGzip(_))
        ));

        // Non-gzip garbage
        assert!(matches!(
            decompress_tgs_bytes(b"not a gzip file"),
            Err(TgsError::InvalidGzip(_))
        ));

        // Truncated/corrupted gzip payload with valid header
        let truncated = &compressed[..compressed.len() / 2];
        assert!(matches!(
            decompress_tgs_bytes(truncated),
            Err(TgsError::InvalidGzip(_))
        ));

        // Valid gzip containing invalid JSON -> clean Parse error, no panic
        let bad_json_tgs = gzip_bytes(b"{not valid lottie json!!!");
        assert!(matches!(
            TgsAnimation::from_tgs_bytes(&bad_json_tgs),
            Err(TgsError::Parse(_))
        ));
    }

    #[test]
    fn rasterizes_embedded_tgs_and_produces_non_empty_rgba_frames() {
        let tgs = gzip_bytes(MINIMAL_LOTTIE_JSON);
        let anim = TgsAnimation::from_tgs_bytes(&tgs).expect("embedded TGS should parse");

        assert_eq!(anim.width(), 100);
        assert_eq!(anim.height(), 100);
        assert_eq!(anim.frame_count(), 30);
        assert!((anim.frame_rate() - 30.0).abs() < f32::EPSILON);
        assert!(!anim.is_static());

        let frame0 = anim
            .render_frame_rgba(0.0, 64, 64)
            .expect("frame 0 should render");
        assert_eq!(frame0.width, 64);
        assert_eq!(frame0.height, 64);
        assert_eq!(frame0.rgba.len(), 64 * 64 * 4);

        let non_zero_alpha_0 = frame0.rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
        assert!(
            non_zero_alpha_0 > 200,
            "expected visible rendered circle pixels, got {non_zero_alpha_0}"
        );

        // Verify animation actually moves between frame 0 and frame 15
        let frame15 = anim
            .render_frame_rgba(15.0, 64, 64)
            .expect("frame 15 should render");
        assert_ne!(
            frame0.rgba, frame15.rgba,
            "animated frames 0 and 15 should differ"
        );

        // Verify gdk::MemoryTexture conversion preserves dimensions
        let texture = frame0.into_memory_texture();
        assert_eq!(texture.width(), 64);
        assert_eq!(texture.height(), 64);

        // Invalid dimensions return Err cleanly without panicking
        assert!(matches!(
            anim.render_frame_rgba(0.0, 0, 64),
            Err(TgsError::InvalidDimensions(0, 64))
        ));
    }

    #[test]
    fn compute_playback_frame_handles_looping_oneshot_and_fps_cap() {
        // 60fps animation with 120 frames, looped, no cap
        assert_eq!(compute_playback_frame(0, 60.0, 120, 60.0, true), Some(0));
        assert_eq!(
            compute_playback_frame(500_000, 60.0, 120, 60.0, true),
            Some(30)
        );
        assert_eq!(
            compute_playback_frame(2_500_000, 60.0, 120, 60.0, true),
            Some(30)
        );

        // Non-looped animation finishes after duration
        assert_eq!(
            compute_playback_frame(2_000_000, 60.0, 120, 60.0, false),
            None
        );

        // 60fps animation capped to 30fps snaps to even frame indices (step=2)
        assert_eq!(
            compute_playback_frame(50_000, 60.0, 120, 30.0, true),
            Some(2)
        );
    }

    #[test]
    fn rasterizes_real_telegram_tgs_fixtures_when_present() {
        let base = std::env::var("TELEGRAM_TGS_FIXTURES_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("../_tg-refs/Unigram/Telegram/Assets"));
        let fixtures = ["Toasts/Gift.tgs", "Toasts/StarsSent.tgs", "Toasts/Premium.tgs"];

        for rel in fixtures {
            let path = base.join(rel);
            if !path.exists() {
                continue;
            }
            let anim = TgsAnimation::from_tgs_file(&path).unwrap_or_else(|e| {
                panic!("real Telegram TGS `{}` failed to parse: {e}", path.display())
            });
            assert!(anim.frame_count() >= 1);
            let (w, h) = anim.scaled_dimensions(160);
            let mid_frame = (anim.frame_count() / 2) as f32;
            let pixels = anim
                .render_frame_rgba(mid_frame, w, h)
                .unwrap_or_else(|e| {
                    panic!(
                        "real Telegram TGS `{}` failed to render: {e}",
                        path.display()
                    )
                });
            assert_eq!(pixels.rgba.len(), (w * h * 4) as usize);
            let visible = pixels.rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
            assert!(
                visible > 0,
                "expected non-empty rendered pixels for real TGS `{}`",
                path.display()
            );
        }
    }

    #[test]
    fn slot_waiter_queue_wakes_in_fifo_order_when_slots_drop() {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let mut slots = Vec::new();
            for _ in 0..MAX_ACTIVE_STICKER_TGS {
                slots.push(
                    TgsPlaybackSlot::try_acquire(TgsSlotKind::Sticker)
                        .expect("slot below cap should succeed"),
                );
            }
            assert!(TgsPlaybackSlot::try_acquire(TgsSlotKind::Sticker).is_none());

            let order = Rc::new(RefCell::new(Vec::new()));
            let acquired_slots = Rc::new(RefCell::new(Vec::new()));

            for idx in 0..3 {
                let order_ref = Rc::clone(&order);
                let acquired_ref = Rc::clone(&acquired_slots);
                enqueue_slot_waiter(
                    TgsSlotKind::Sticker,
                    Box::new(move || {
                        if let Some(slot) = TgsPlaybackSlot::try_acquire(TgsSlotKind::Sticker) {
                            order_ref.borrow_mut().push(idx);
                            acquired_ref.borrow_mut().push(slot);
                            true
                        } else {
                            false
                        }
                    }),
                );
            }

            // Dropping one slot wakes only waiter 0 (since cap is 12 again).
            slots.pop();
            while ctx.pending() {
                ctx.iteration(false);
            }
            assert_eq!(*order.borrow(), vec![0]);

            // Dropping two more slots wakes waiters 1 and 2 in FIFO order.
            slots.pop();
            slots.pop();
            while ctx.pending() {
                ctx.iteration(false);
            }
            assert_eq!(*order.borrow(), vec![0, 1, 2]);
        })
        .expect("acquire thread-default MainContext");
    }
}
