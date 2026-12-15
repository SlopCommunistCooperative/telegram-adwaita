use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;

use gtk::gio;

use crate::services::texture_cache::ByteBoundedLru;
use crate::utils;

/// Maximum number of file paths checked in a single background thread-pool hop.
const BATCH_SIZE: usize = 128;

/// Upper bound on remembered verified `(client_id, file_id) -> path` entries so
/// memory usage stays bounded across long-running sessions.
const MAX_VERIFIED_CACHE: usize = 16_384;

/// A local file that TDLib believes is downloaded and should be verified on disk.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FileVerificationEntry {
    pub(crate) client_id: i32,
    pub(crate) file_id: i32,
    pub(crate) local_path: String,
}

impl FileVerificationEntry {
    pub(crate) fn new(client_id: i32, file_id: i32, local_path: impl Into<String>) -> Self {
        Self {
            client_id,
            file_id,
            local_path: local_path.into(),
        }
    }
}

/// Deduplicating FIFO queue of local files awaiting off-thread existence verification.
pub(crate) struct FileVerifierQueue {
    pending: Vec<FileVerificationEntry>,
    queued_keys: HashSet<(i32, i32)>,
    verified_paths: ByteBoundedLru<(i32, i32), String>,
}

impl Default for FileVerifierQueue {
    fn default() -> Self {
        Self::with_max_verified_cache(MAX_VERIFIED_CACHE)
    }
}

impl std::fmt::Debug for FileVerifierQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileVerifierQueue")
            .field("pending_len", &self.pending.len())
            .field("queued_len", &self.queued_keys.len())
            .finish_non_exhaustive()
    }
}

impl FileVerifierQueue {
    pub(crate) fn with_max_verified_cache(max_verified_cache: usize) -> Self {
        Self {
            pending: Vec::new(),
            queued_keys: HashSet::new(),
            verified_paths: ByteBoundedLru::new(max_verified_cache),
        }
    }

    pub(crate) fn enqueue(&mut self, entry: FileVerificationEntry) -> bool {
        if entry.file_id <= 0 || entry.local_path.is_empty() {
            return false;
        }

        let key = (entry.client_id, entry.file_id);
        if self.queued_keys.contains(&key) {
            return false;
        }
        if self.verified_paths.get(&key) == Some(&entry.local_path) {
            return false;
        }

        self.queued_keys.insert(key);
        self.pending.push(entry);
        true
    }

    pub(crate) fn take_batch(&mut self, max_batch_size: usize) -> Vec<FileVerificationEntry> {
        if self.pending.is_empty() || max_batch_size == 0 {
            return Vec::new();
        }

        let count = self.pending.len().min(max_batch_size);
        let batch: Vec<FileVerificationEntry> = self.pending.drain(..count).collect();

        for entry in &batch {
            let key = (entry.client_id, entry.file_id);
            self.queued_keys.remove(&key);
            self.verified_paths.insert(key, entry.local_path.clone(), 1);
        }

        batch
    }

    pub(crate) fn mark_missing(&mut self, client_id: i32, file_id: i32) {
        self.verified_paths.remove(&(client_id, file_id));
    }

    #[cfg(test)]
    pub(crate) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn verified_len(&self) -> usize {
        self.verified_paths.len()
    }
}

/// Filters `entries` on the calling thread (intended for `gio::spawn_blocking`),
/// returning only entries whose `local_path` does not exist on disk.
pub(crate) fn find_missing_files(
    entries: Vec<FileVerificationEntry>,
) -> Vec<FileVerificationEntry> {
    entries
        .into_iter()
        .filter(|entry| !entry.local_path.is_empty() && !Path::new(&entry.local_path).exists())
        .collect()
}

#[derive(Default)]
struct VerifierState {
    queue: FileVerifierQueue,
    draining: bool,
}

thread_local! {
    static VERIFIER: RefCell<VerifierState> = RefCell::new(VerifierState::default());
}

/// Queues a `(client_id, file_id, local_path)` triple for background disk verification.
///
/// Inspired by Unigram's `ClientService.Files.cs`: a single drain loop batches all
/// bursts of incoming file updates and checks `Path::exists()` off the main thread,
/// issuing `tdlib::functions::delete_file` when a cached file has disappeared from disk.
pub(crate) fn enqueue(client_id: i32, file_id: i32, local_path: impl Into<String>) {
    let entry = FileVerificationEntry::new(client_id, file_id, local_path);

    let should_start_drain = VERIFIER.with(|state| {
        let mut state = state.borrow_mut();
        if !state.queue.enqueue(entry) {
            return false;
        }
        if state.draining {
            false
        } else {
            state.draining = true;
            true
        }
    });

    if should_start_drain {
        utils::spawn(drain_loop());
    }
}

async fn drain_loop() {
    loop {
        let batch = VERIFIER.with(|state| {
            let mut state = state.borrow_mut();
            let batch = state.queue.take_batch(BATCH_SIZE);
            if batch.is_empty() {
                state.draining = false;
            }
            batch
        });

        if batch.is_empty() {
            break;
        }

        let missing = match gio::spawn_blocking(move || find_missing_files(batch)).await {
            Ok(missing) => missing,
            Err(e) => {
                log::warn!("File verification worker task failed: {e:?}");
                continue;
            }
        };

        for entry in missing {
            VERIFIER.with(|state| {
                state
                    .borrow_mut()
                    .queue
                    .mark_missing(entry.client_id, entry.file_id);
            });

            log::debug!(
                "Local TDLib file missing on disk (client={}, file_id={}, path={}), requesting deleteFile",
                entry.client_id,
                entry.file_id,
                entry.local_path
            );

            if let Err(e) = tdlib::functions::delete_file(entry.file_id, entry.client_id).await {
                log::debug!(
                    "Failed to delete missing TDLib file (file_id={}): {:?}",
                    entry.file_id,
                    e
                );
            }
        }
    }
}

/// Queues a TDLib `File` for verification if TDLib reports it as locally downloaded.
pub(crate) fn verify_td_file(client_id: i32, file: &tdlib::types::File) {
    if file.local.is_downloading_completed && !file.local.path.is_empty() {
        enqueue(client_id, file.id, file.local.path.clone());
    }
}

/// Queues downloaded chat photo files for verification.
pub(crate) fn verify_chat_photo(client_id: i32, photo: &tdlib::types::ChatPhotoInfo) {
    verify_td_file(client_id, &photo.small);
    verify_td_file(client_id, &photo.big);
}

/// Queues downloaded user profile photo files for verification.
pub(crate) fn verify_profile_photo(client_id: i32, photo: &tdlib::types::ProfilePhoto) {
    verify_td_file(client_id, &photo.small);
    verify_td_file(client_id, &photo.big);
}

/// Queues any locally-downloaded media files referenced by a message's content.
pub(crate) fn verify_message_content(client_id: i32, content: &tdlib::enums::MessageContent) {
    use tdlib::enums::MessageContent::*;

    match content {
        MessagePhoto(data) => {
            for size in &data.photo.sizes {
                verify_td_file(client_id, &size.photo);
            }
        }
        MessageVideo(data) => {
            verify_td_file(client_id, &data.video.video);
            if let Some(thumb) = &data.video.thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        MessageAnimation(data) => {
            verify_td_file(client_id, &data.animation.animation);
            if let Some(thumb) = &data.animation.thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        MessageDocument(data) => {
            verify_td_file(client_id, &data.document.document);
            if let Some(thumb) = &data.document.thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        MessageAudio(data) => {
            verify_td_file(client_id, &data.audio.audio);
            if let Some(thumb) = &data.audio.album_cover_thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        MessageVoiceNote(data) => {
            verify_td_file(client_id, &data.voice_note.voice);
        }
        MessageVideoNote(data) => {
            verify_td_file(client_id, &data.video_note.video);
            if let Some(thumb) = &data.video_note.thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        MessageSticker(data) => {
            verify_td_file(client_id, &data.sticker.sticker);
            if let Some(thumb) = &data.sticker.thumbnail {
                verify_td_file(client_id, &thumb.file);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_missing_files_filters_existing_and_missing_paths() {
        let dir = temp_dir::TempDir::new().expect("create temp dir");
        let existing_a = dir.path().join("photo_a.jpg");
        let existing_b = dir.path().join("video_b.mp4");
        let missing_c = dir.path().join("deleted_c.jpg");
        let missing_d = dir.path().join("deleted_d.webp");

        std::fs::write(&existing_a, b"jpeg-bytes").expect("write existing_a");
        std::fs::write(&existing_b, b"mp4-bytes").expect("write existing_b");

        let batch = vec![
            FileVerificationEntry::new(1, 10, existing_a.to_string_lossy().into_owned()),
            FileVerificationEntry::new(1, 11, missing_c.to_string_lossy().into_owned()),
            FileVerificationEntry::new(1, 12, existing_b.to_string_lossy().into_owned()),
            FileVerificationEntry::new(2, 13, missing_d.to_string_lossy().into_owned()),
            FileVerificationEntry::new(1, 14, String::new()),
        ];

        let missing = find_missing_files(batch);
        let missing_ids: Vec<(i32, i32)> = missing
            .into_iter()
            .map(|e| (e.client_id, e.file_id))
            .collect();

        assert_eq!(missing_ids, vec![(1, 11), (2, 13)]);
    }

    #[test]
    fn queue_deduplicates_pending_and_verified_entries() {
        let mut queue = FileVerifierQueue::default();

        // Invalid entries are rejected
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 0, "/tmp/a")));
        assert!(!queue.enqueue(FileVerificationEntry::new(1, -5, "/tmp/a")));
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 1, "")));

        // First enqueue succeeds; duplicate pending entry is ignored
        assert!(queue.enqueue(FileVerificationEntry::new(1, 42, "/tmp/photo.jpg")));
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 42, "/tmp/photo.jpg")));
        // Same file_id on a different client_id is tracked separately
        assert!(queue.enqueue(FileVerificationEntry::new(2, 42, "/tmp/photo.jpg")));
        assert_eq!(queue.pending_len(), 2);

        let batch = queue.take_batch(10);
        assert_eq!(batch.len(), 2);
        assert_eq!(queue.pending_len(), 0);

        // Already-verified entry with the same path is skipped
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 42, "/tmp/photo.jpg")));

        // Path change triggers re-verification
        assert!(queue.enqueue(FileVerificationEntry::new(1, 42, "/tmp/photo_v2.jpg")));
        assert_eq!(queue.pending_len(), 1);
        let _ = queue.take_batch(10);

        // Marking a file missing clears it so a future re-download is verified again
        queue.mark_missing(1, 42);
        assert!(queue.enqueue(FileVerificationEntry::new(1, 42, "/tmp/photo_v2.jpg")));
    }

    #[test]
    fn queue_batches_in_fixed_chunks() {
        let mut queue = FileVerifierQueue::default();
        for id in 1..=5 {
            assert!(queue.enqueue(FileVerificationEntry::new(1, id, format!("/tmp/f{id}"))));
        }

        let b1 = queue.take_batch(2);
        assert_eq!(b1.iter().map(|e| e.file_id).collect::<Vec<_>>(), vec![1, 2]);
        let b2 = queue.take_batch(2);
        assert_eq!(b2.iter().map(|e| e.file_id).collect::<Vec<_>>(), vec![3, 4]);
        let b3 = queue.take_batch(2);
        assert_eq!(b3.iter().map(|e| e.file_id).collect::<Vec<_>>(), vec![5]);
        assert!(queue.take_batch(2).is_empty());
    }

    #[test]
    fn verified_cache_evicts_lru_without_wiping_recent_entries() {
        let mut queue = FileVerifierQueue::with_max_verified_cache(3);

        for id in 1..=3 {
            assert!(queue.enqueue(FileVerificationEntry::new(1, id, format!("/tmp/f{id}"))));
        }
        assert_eq!(queue.take_batch(10).len(), 3);
        assert_eq!(queue.verified_len(), 3);

        // Touch file 1 via enqueue check so file 2 becomes LRU (order: 1, 3, 2)
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 1, "/tmp/f1")));

        // Inserting file 4 exceeds cap=3; only LRU (file 2) should be evicted
        assert!(queue.enqueue(FileVerificationEntry::new(1, 4, "/tmp/f4")));
        assert_eq!(queue.take_batch(10).len(), 1);
        assert_eq!(queue.verified_len(), 3);

        // Recent entries 1, 3, 4 remain cached (skipped on enqueue)
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 1, "/tmp/f1")));
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 3, "/tmp/f3")));
        assert!(!queue.enqueue(FileVerificationEntry::new(1, 4, "/tmp/f4")));

        // Evicted entry 2 must be re-queued
        assert!(queue.enqueue(FileVerificationEntry::new(1, 2, "/tmp/f2")));
    }
}
