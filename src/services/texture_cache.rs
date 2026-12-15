use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use async_channel::{bounded, Sender};
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use image::io::Reader as ImageReader;

use crate::utils;

/// Default memory budget for decoded textures (160 MiB — avoids LRU thrashing in media-rich chats).
const DEFAULT_MAX_BYTES: usize = 160 * 1024 * 1024;
/// Maximum concurrent background image decodes so fast scrolling never starves the GTK/compositor threads.
const MAX_CONCURRENT_IMAGE_DECODES: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TextureKey {
    File { file_id: i32, max_size: u32 },
    MiniThumbnail(u64),
}

struct Node<K, V> {
    key: K,
    value: V,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Memory-bounded O(1) LRU cache.
pub(crate) struct ByteBoundedLru<K, V> {
    nodes: Vec<Option<Node<K, V>>>,
    free_list: Vec<usize>,
    map: HashMap<K, usize>,
    head: Option<usize>,
    tail: Option<usize>,
    total_bytes: usize,
    max_bytes: usize,
}

impl<K: Eq + Hash + Clone, V> ByteBoundedLru<K, V> {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            nodes: Vec::new(),
            free_list: Vec::new(),
            map: HashMap::new(),
            head: None,
            tail: None,
            total_bytes: 0,
            max_bytes,
        }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        let idx = *self.map.get(key)?;
        self.move_to_front(idx);
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    pub(crate) fn get_matching<F: Fn(&K) -> bool>(&self, predicate: F) -> Option<&V> {
        let mut cursor = self.head;
        while let Some(idx) = cursor {
            let node = self.nodes[idx].as_ref()?;
            if predicate(&node.key) {
                return Some(&node.value);
            }
            cursor = node.next;
        }
        None
    }

    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let idx = self.map.remove(key)?;
        self.detach(idx);
        let node = self.nodes[idx].take()?;
        self.total_bytes = self.total_bytes.saturating_sub(node.bytes);
        self.free_list.push(idx);
        Some(node.value)
    }

    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.max_bytes {
            return;
        }

        if let Some(&idx) = self.map.get(&key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                self.total_bytes = self.total_bytes.saturating_sub(node.bytes) + bytes;
                node.value = value;
                node.bytes = bytes;
            }
            self.move_to_front(idx);
            self.evict_excess();
            return;
        }

        let idx = if let Some(free_idx) = self.free_list.pop() {
            self.nodes[free_idx] = Some(Node {
                key: key.clone(),
                value,
                bytes,
                prev: None,
                next: None,
            });
            free_idx
        } else {
            let idx = self.nodes.len();
            self.nodes.push(Some(Node {
                key: key.clone(),
                value,
                bytes,
                prev: None,
                next: None,
            }));
            idx
        };

        self.map.insert(key, idx);
        self.push_front(idx);
        self.total_bytes += bytes;
        self.evict_excess();
    }

    #[cfg(test)]
    pub(crate) fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    fn detach(&mut self, idx: usize) {
        let (prev, next) = {
            let node = self.nodes[idx].as_ref().unwrap();
            (node.prev, node.next)
        };

        match prev {
            Some(p) => self.nodes[p].as_mut().unwrap().next = next,
            None => self.head = next,
        }

        match next {
            Some(n) => self.nodes[n].as_mut().unwrap().prev = prev,
            None => self.tail = prev,
        }

        if let Some(node) = self.nodes[idx].as_mut() {
            node.prev = None;
            node.next = None;
        }
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes[idx].as_mut() {
            node.prev = None;
            node.next = old_head;
        }

        match old_head {
            Some(h) => self.nodes[h].as_mut().unwrap().prev = Some(idx),
            None => self.tail = Some(idx),
        }

        self.head = Some(idx);
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_front(idx);
    }

    fn evict_excess(&mut self) {
        while self.total_bytes > self.max_bytes {
            let Some(tail_idx) = self.tail else {
                break;
            };
            self.detach(tail_idx);
            if let Some(node) = self.nodes[tail_idx].take() {
                self.map.remove(&node.key);
                self.total_bytes = self.total_bytes.saturating_sub(node.bytes);
                self.free_list.push(tail_idx);
            }
        }
    }
}

struct TextureCacheState {
    lru: ByteBoundedLru<TextureKey, gdk::Texture>,
    in_flight: HashMap<TextureKey, Vec<Sender<Option<gdk::Texture>>>>,
}

impl Default for TextureCacheState {
    fn default() -> Self {
        Self {
            lru: ByteBoundedLru::new(DEFAULT_MAX_BYTES),
            in_flight: HashMap::new(),
        }
    }
}

struct DecodeLimiter {
    active: usize,
    max: usize,
    waiters: VecDeque<Sender<()>>,
}

impl DecodeLimiter {
    fn new(max: usize) -> Self {
        Self {
            active: 0,
            max,
            waiters: VecDeque::new(),
        }
    }

    fn try_acquire(&mut self) -> bool {
        if self.active < self.max {
            self.active += 1;
            true
        } else {
            false
        }
    }

    fn enqueue_waiter(&mut self) -> async_channel::Receiver<()> {
        let (tx, rx) = bounded(1);
        self.waiters.push_back(tx);
        rx
    }

    fn release(&mut self) {
        while let Some(tx) = self.waiters.pop_front() {
            if tx.try_send(()).is_ok() {
                return;
            }
        }
        self.active = self.active.saturating_sub(1);
    }
}

struct DecodePermit;

impl Drop for DecodePermit {
    fn drop(&mut self) {
        DECODE_LIMITER.with(|limiter| limiter.borrow_mut().release());
    }
}

async fn acquire_decode_permit() -> DecodePermit {
    let maybe_rx = DECODE_LIMITER.with(|limiter| {
        let mut guard = limiter.borrow_mut();
        if guard.try_acquire() {
            None
        } else {
            Some(guard.enqueue_waiter())
        }
    });
    if let Some(rx) = maybe_rx {
        let _ = rx.recv().await;
    }
    DecodePermit
}

thread_local! {
    static TEXTURE_CACHE: RefCell<TextureCacheState> = RefCell::new(TextureCacheState::default());
    static DECODE_LIMITER: RefCell<DecodeLimiter> = RefCell::new(DecodeLimiter::new(MAX_CONCURRENT_IMAGE_DECODES));
}

fn estimate_texture_bytes(texture: &gdk::Texture) -> usize {
    (texture.width().max(1) as usize) * (texture.height().max(1) as usize) * 4
}

fn hash_bytes(data: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

/// Fast synchronous cache lookup for a decoded file texture.
pub(crate) fn get_cached_file(file_id: i32, max_size: u32) -> Option<gdk::Texture> {
    if file_id == 0 {
        return None;
    }
    let key = TextureKey::File { file_id, max_size };
    TEXTURE_CACHE.with(|cache| cache.borrow_mut().lru.get(&key).cloned())
}

/// Synchronous cache lookup for any previously decoded resolution of `file_id`,
/// preventing blank flashes when HiDPI scale factor changes or recycling across sizes.
pub(crate) fn get_cached_file_any_size(file_id: i32) -> Option<gdk::Texture> {
    if file_id == 0 {
        return None;
    }
    TEXTURE_CACHE.with(|cache| {
        cache
            .borrow()
            .lru
            .get_matching(|k| matches!(k, TextureKey::File { file_id: fid, .. } if *fid == file_id))
            .cloned()
    })
}

/// Inserts an already-decoded texture (e.g. WebM sticker frame 0) into the LRU cache.
pub(crate) fn insert_cached_file(file_id: i32, max_size: u32, texture: gdk::Texture) {
    if file_id == 0 {
        return;
    }
    let bytes = estimate_texture_bytes(&texture);
    let key = TextureKey::File { file_id, max_size };
    TEXTURE_CACHE.with(|cache| {
        cache.borrow_mut().lru.insert(key, texture, bytes);
    });
}

/// Decodes (with optional downscaling) an image file on a background thread,
/// deduplicating concurrent requests for the same `(file_id, max_size)` key
/// and storing the resulting texture in the memory-bounded LRU cache.
pub(crate) async fn load_file_texture(
    file_id: i32,
    path: String,
    max_size: u32,
) -> Option<gdk::Texture> {
    if path.is_empty() {
        return None;
    }

    if file_id == 0 {
        let _permit = acquire_decode_permit().await;
        return match gio::spawn_blocking(move || utils::decode_image_from_path_scaled(&path, max_size)).await {
            Ok(Ok(tex)) => Some(tex.upcast()),
            Ok(Err(e)) => {
                log::warn!("Failed to decode image: {e:?}");
                None
            }
            Err(e) => {
                log::warn!("Image decode task failed: {e:?}");
                None
            }
        };
    }

    let key = TextureKey::File { file_id, max_size };
    let receiver = TEXTURE_CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if let Some(tex) = state.lru.get(&key) {
            return Ok(tex.clone());
        }

        let (tx, rx) = bounded(1);
        if let Some(waiters) = state.in_flight.get_mut(&key) {
            waiters.push(tx);
            return Err(rx);
        }

        state.in_flight.insert(key.clone(), vec![tx]);

        // Spawn a detached task so cancelling one caller never leaks `in_flight`
        // or drops results for other concurrent callers waiting on the same key.
        let key_for_task = key.clone();
        utils::spawn(async move {
            let _permit = acquire_decode_permit().await;
            let decoded =
                gio::spawn_blocking(move || utils::decode_image_from_path_scaled(&path, max_size))
                    .await;
            drop(_permit);
            let texture = match decoded {
                Ok(Ok(mem_tex)) => Some(mem_tex.upcast::<gdk::Texture>()),
                Ok(Err(e)) => {
                    log::warn!("Failed to decode image (file_id={file_id}): {e:?}");
                    None
                }
                Err(e) => {
                    log::warn!("Image decode task failed (file_id={file_id}): {e:?}");
                    None
                }
            };

            let waiters = TEXTURE_CACHE.with(|cache| {
                let mut state = cache.borrow_mut();
                if let Some(ref tex) = texture {
                    let bytes = estimate_texture_bytes(tex);
                    state.lru.insert(key_for_task.clone(), tex.clone(), bytes);
                }
                state.in_flight.remove(&key_for_task).unwrap_or_default()
            });

            for tx in waiters {
                let _ = tx.try_send(texture.clone());
            }
        });

        Err(rx)
    });

    match receiver {
        Ok(tex) => Some(tex),
        Err(rx) => rx.recv().await.ok().flatten(),
    }
}

fn decode_minithumbnail_memory_texture(base64_data: &str) -> Option<gdk::MemoryTexture> {
    let raw = glib::base64_decode(base64_data);
    if raw.is_empty() {
        return None;
    }

    let dynamic_image = ImageReader::new(std::io::Cursor::new(raw))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let rgba = dynamic_image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }

    let stride = (width as usize) * 4;
    let bytes = glib::Bytes::from_owned(rgba.into_raw());
    Some(gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        stride,
    ))
}

/// Fast synchronous cache lookup for an already-decoded inline minithumbnail.
pub(crate) fn get_cached_minithumbnail(base64_data: &str) -> Option<gdk::Texture> {
    if base64_data.is_empty() {
        return None;
    }
    let key = TextureKey::MiniThumbnail(hash_bytes(base64_data));
    TEXTURE_CACHE.with(|cache| cache.borrow_mut().lru.get(&key).cloned())
}

/// Decodes a base64 minithumbnail on a background thread (`gio::spawn_blocking`),
/// coalescing concurrent requests for the same payload and storing the texture
/// in the memory-bounded LRU cache.
pub(crate) async fn load_minithumbnail_async(base64_data: String) -> Option<gdk::Texture> {
    if base64_data.is_empty() {
        return None;
    }

    let key = TextureKey::MiniThumbnail(hash_bytes(&base64_data));
    let receiver = TEXTURE_CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if let Some(tex) = state.lru.get(&key) {
            return Ok(tex.clone());
        }

        let (tx, rx) = bounded(1);
        if let Some(waiters) = state.in_flight.get_mut(&key) {
            waiters.push(tx);
            return Err(rx);
        }

        state.in_flight.insert(key.clone(), vec![tx]);

        let key_for_task = key.clone();
        utils::spawn(async move {
            let _permit = acquire_decode_permit().await;
            let decoded =
                gio::spawn_blocking(move || decode_minithumbnail_memory_texture(&base64_data)).await;
            drop(_permit);
            let texture = match decoded {
                Ok(Some(mem_tex)) => Some(mem_tex.upcast::<gdk::Texture>()),
                Ok(None) => None,
                Err(e) => {
                    log::warn!("Minithumbnail decode task failed: {e:?}");
                    None
                }
            };

            let waiters = TEXTURE_CACHE.with(|cache| {
                let mut state = cache.borrow_mut();
                if let Some(ref tex) = texture {
                    let bytes = estimate_texture_bytes(tex);
                    state.lru.insert(key_for_task.clone(), tex.clone(), bytes);
                }
                state.in_flight.remove(&key_for_task).unwrap_or_default()
            });

            for tx in waiters {
                let _ = tx.try_send(texture.clone());
            }
        });

        Err(rx)
    });

    match receiver {
        Ok(tex) => Some(tex),
        Err(rx) => rx.recv().await.ok().flatten(),
    }
}

/// Returns a cached texture for a tiny inline base64 minithumbnail, decoding it
/// once on first access.
pub(crate) fn get_or_decode_minithumbnail(base64_data: &str) -> Option<gdk::Texture> {
    if base64_data.is_empty() {
        return None;
    }

    let key = TextureKey::MiniThumbnail(hash_bytes(base64_data));
    if let Some(tex) = TEXTURE_CACHE.with(|cache| cache.borrow_mut().lru.get(&key).cloned()) {
        return Some(tex);
    }

    let bytes = glib::Bytes::from_owned(glib::base64_decode(base64_data));
    let texture = gdk::Texture::from_bytes(&bytes).ok()?;
    let size = estimate_texture_bytes(&texture);

    TEXTURE_CACHE.with(|cache| {
        cache.borrow_mut().lru.insert(key, texture.clone(), size);
    });

    Some(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_least_recently_used_within_budget() {
        let mut lru = ByteBoundedLru::new(100);
        lru.insert("a", 1, 40);
        lru.insert("b", 2, 40);
        assert_eq!(lru.total_bytes(), 80);

        // Touch "a" so "b" becomes LRU
        assert_eq!(lru.get(&"a"), Some(&1));

        // Inserting "c" (40 bytes) should evict "b", keeping "a" and "c"
        lru.insert("c", 3, 40);
        assert_eq!(lru.total_bytes(), 80);
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.get(&"b"), None);
        assert_eq!(lru.get(&"a"), Some(&1));
        assert_eq!(lru.get(&"c"), Some(&3));
    }

    #[test]
    fn lru_updates_existing_key_and_skips_oversized() {
        let mut lru = ByteBoundedLru::new(50);
        lru.insert("huge", 99, 60);
        assert_eq!(lru.len(), 0);
        assert_eq!(lru.total_bytes(), 0);

        lru.insert("x", 1, 30);
        lru.insert("x", 2, 45);
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.total_bytes(), 45);
        assert_eq!(lru.get(&"x"), Some(&2));
    }

    #[test]
    fn lru_evicts_multiple_entries_removes_and_reuses_slots() {
        let mut lru = ByteBoundedLru::new(100);
        lru.insert(TextureKey::File { file_id: 1, max_size: 64 }, 10, 30);
        lru.insert(TextureKey::File { file_id: 2, max_size: 64 }, 20, 30);
        lru.insert(TextureKey::MiniThumbnail(3), 30, 30);
        assert_eq!(lru.total_bytes(), 90);
        assert_eq!(lru.len(), 3);

        // Touch file 1 so order (MRU -> LRU) is: 1, 3, 2
        assert_eq!(lru.get(&TextureKey::File { file_id: 1, max_size: 64 }), Some(&10));

        // Remove entry 3 explicitly
        assert_eq!(lru.remove(&TextureKey::MiniThumbnail(3)), Some(30));
        assert!(!lru.contains_key(&TextureKey::MiniThumbnail(3)));
        assert_eq!(lru.total_bytes(), 60);
        assert_eq!(lru.len(), 2);

        // Insert a 75-byte entry: must evict LRU (file 2) so total_bytes <= 100 (75 <= 100, 75+30=105 > 100 so file 1 too)
        lru.insert(TextureKey::File { file_id: 4, max_size: 128 }, 40, 75);
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.total_bytes(), 75);
        assert_eq!(lru.get(&TextureKey::File { file_id: 2, max_size: 64 }), None);
        assert_eq!(lru.get(&TextureKey::File { file_id: 1, max_size: 64 }), None);
        assert_eq!(lru.get(&TextureKey::File { file_id: 4, max_size: 128 }), Some(&40));
    }

    #[test]
    fn decode_limiter_caps_concurrency_and_wakes_waiters_fifo() {
        let mut limiter = DecodeLimiter::new(2);
        assert!(limiter.try_acquire());
        assert!(limiter.try_acquire());
        assert!(!limiter.try_acquire());

        let rx1 = limiter.enqueue_waiter();
        let rx2 = limiter.enqueue_waiter();
        assert!(rx1.try_recv().is_err());

        limiter.release();
        assert!(rx1.try_recv().is_ok());
        assert!(rx2.try_recv().is_err());

        limiter.release();
        assert!(rx2.try_recv().is_ok());

        limiter.release();
        limiter.release();
        assert_eq!(limiter.active, 0);
    }
}
