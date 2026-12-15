//! Persistent per-`(session, bot)` key-value storage backing the Telegram Mini Apps
//! `DeviceStorage` and `SecureStorage` JS APIs.
//!
//! The data lives in one small JSON file per bot under
//! `<data_dir>/webapps/<session_key>/<bot_user_id>.json` with `0600` permissions:
//!
//! ```json
//! { "device": { "key": "value" }, "secure": { "key": "value" } }
//! ```
//!
//! The store is intentionally stateless: every operation re-reads the file, mutates it and
//! atomically replaces it (tmp file + rename). Several Mini App windows of the same bot
//! therefore always see a consistent view and no in-memory cache can go stale.
//!
//! NOTE: Telegram's `SecureStorage` is backed by the platform keychain on mobile devices.
//! There is no portable keychain API wired into this application yet, so the secure area is
//! stored in the same (user-only readable) file; `restore_key` is reported as unavailable.

// The public API is consumed by `ui::session::content::web_app_window`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;

static PATH_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(0);

fn lock_for_path(path: &Path) -> Arc<Mutex<()>> {
    let table = PATH_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = table.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(path.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    )
}

/// Maximum number of keys in one storage area.
pub(crate) const MAX_KEYS: usize = 1024;
/// Maximum length of a key in bytes.
pub(crate) const MAX_KEY_BYTES: usize = 128;
/// Maximum length of a `SecureStorage` value in bytes.
pub(crate) const MAX_SECURE_VALUE_BYTES: usize = 5 * 1024;
/// Maximum length of a `DeviceStorage` value, and the total size cap of the area, in bytes.
pub(crate) const MAX_DEVICE_TOTAL_BYTES: usize = 5 * 1024 * 1024;

/// Which of the two Mini App storage areas an operation targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageKind {
    Device,
    Secure,
}

impl StorageKind {
    fn max_value_bytes(self) -> usize {
        match self {
            Self::Device => MAX_DEVICE_TOTAL_BYTES,
            Self::Secure => MAX_SECURE_VALUE_BYTES,
        }
    }

    fn max_total_bytes(self) -> usize {
        MAX_DEVICE_TOTAL_BYTES
    }
}

/// Error codes as understood by the Mini App JS SDK (`*_failed` events carry `error: <code>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageError {
    KeyInvalid,
    ValueInvalid,
    QuotaExceeded,
    RestoreUnavailable,
    UnknownError,
}

impl StorageError {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::KeyInvalid => "KEY_INVALID",
            Self::ValueInvalid => "VALUE_INVALID",
            Self::QuotaExceeded => "QUOTA_EXCEEDED",
            Self::RestoreUnavailable => "RESTORE_UNAVAILABLE",
            Self::UnknownError => "UNKNOWN_ERROR",
        }
    }
}

#[derive(Debug, Default)]
struct StorageFile {
    device: BTreeMap<String, String>,
    secure: BTreeMap<String, String>,
}

impl StorageFile {
    fn from_json(value: &serde_json::Value) -> Self {
        fn area(value: &serde_json::Value, name: &str) -> BTreeMap<String, String> {
            value
                .get(name)
                .and_then(|v| v.as_object())
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                        .collect()
                })
                .unwrap_or_default()
        }

        Self {
            device: area(value, "device"),
            secure: area(value, "secure"),
        }
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "device": self.device, "secure": self.secure })
    }

    fn area(&self, kind: StorageKind) -> &BTreeMap<String, String> {
        match kind {
            StorageKind::Device => &self.device,
            StorageKind::Secure => &self.secure,
        }
    }

    fn area_mut(&mut self, kind: StorageKind) -> &mut BTreeMap<String, String> {
        match kind {
            StorageKind::Device => &mut self.device,
            StorageKind::Secure => &mut self.secure,
        }
    }
}

/// Handle to the storage file of one bot in one session.
#[derive(Debug, Clone)]
pub(crate) struct WebAppStorage {
    path: PathBuf,
}

impl WebAppStorage {
    /// Opens the storage of `bot_user_id` below `root` (usually `<data_dir>/webapps`).
    ///
    /// `session_key` identifies the Telegram account (e.g. the own user id); it is sanitized
    /// so it can never escape `root`.
    pub(crate) fn new(root: &Path, session_key: &str, bot_user_id: i64) -> Self {
        Self {
            path: root
                .join(sanitize_path_component(session_key))
                .join(format!("{bot_user_id}.json")),
        }
    }

    /// Opens the storage below the application data directory.
    pub(crate) fn for_bot(session_key: &str, bot_user_id: i64) -> Self {
        Self::new(&crate::utils::data_dir().join("webapps"), session_key, bot_user_id)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Stores `value` under `key`; `None` removes the key.
    pub(crate) fn save(
        &self,
        kind: StorageKind,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), StorageError> {
        validate_key(key)?;
        if let Some(value) = value {
            if value.len() > kind.max_value_bytes() {
                return Err(StorageError::QuotaExceeded);
            }
        }

        let path_lock = lock_for_path(&self.path);
        let _guard = path_lock.lock().unwrap_or_else(|e| e.into_inner());

        let mut file = self.load()?;
        let area = file.area_mut(kind);

        match value {
            Some(value) => {
                if !area.contains_key(key) && area.len() >= MAX_KEYS {
                    return Err(StorageError::QuotaExceeded);
                }
                area.insert(key.to_owned(), value.to_owned());
            }
            None => {
                area.remove(key);
            }
        }

        if area_size(area) > kind.max_total_bytes() {
            return Err(StorageError::QuotaExceeded);
        }

        self.store(&file)
    }

    /// Returns the value stored under `key`, if any.
    pub(crate) fn get(&self, kind: StorageKind, key: &str) -> Result<Option<String>, StorageError> {
        validate_key(key)?;
        let path_lock = lock_for_path(&self.path);
        let _guard = path_lock.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.load()?.area(kind).get(key).cloned())
    }

    /// Removes every key of the given area.
    pub(crate) fn clear(&self, kind: StorageKind) -> Result<(), StorageError> {
        let path_lock = lock_for_path(&self.path);
        let _guard = path_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load()?;
        if file.area(kind).is_empty() {
            return Ok(());
        }
        file.area_mut(kind).clear();
        self.store(&file)
    }

    /// Number of keys in the given area.
    pub(crate) fn len(&self, kind: StorageKind) -> usize {
        let path_lock = lock_for_path(&self.path);
        let _guard = path_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.load()
            .map(|file| file.area(kind).len())
            .unwrap_or_default()
    }

    /// Secure storage restore ("transfer the key from another device") is not available.
    pub(crate) fn restore(&self, _key: &str) -> Result<Option<String>, StorageError> {
        Err(StorageError::RestoreUnavailable)
    }

    fn load(&self) -> Result<StorageFile, StorageError> {
        match fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(value) if value.is_object() => Ok(StorageFile::from_json(&value)),
                Ok(_) => {
                    log::warn!(
                        "Corrupt Mini App storage {:?}: expected JSON object",
                        self.path
                    );
                    Err(StorageError::UnknownError)
                }
                Err(e) => {
                    log::warn!("Corrupt Mini App storage {:?}: {e}", self.path);
                    Err(StorageError::UnknownError)
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(StorageFile::default()),
            Err(e) => {
                log::warn!("Could not read Mini App storage {:?}: {e}", self.path);
                Err(StorageError::UnknownError)
            }
        }
    }

    fn store(&self, file: &StorageFile) -> Result<(), StorageError> {
        self.try_store(file).map_err(|e| {
            log::error!("Could not write Mini App storage {:?}: {e}", self.path);
            StorageError::UnknownError
        })
    }

    fn try_store(&self, file: &StorageFile) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
        create_private_dir_all(parent)?;

        let bytes = serde_json::to_vec(&file.to_json()).map_err(io::Error::other)?;
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("storage.json");
        let tmp_id = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{file_name}.{}.{tmp_id}.tmp", std::process::id()));

        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }

        let mut out = options.open(&tmp)?;
        let result = out.write_all(&bytes).and_then(|_| out.sync_all());
        drop(out);

        match result.and_then(|_| fs::rename(&tmp, &self.path)) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }
}

fn validate_key(key: &str) -> Result<(), StorageError> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        Err(StorageError::KeyInvalid)
    } else {
        Ok(())
    }
}

fn area_size(area: &BTreeMap<String, String>) -> usize {
    area.iter().map(|(k, v)| k.len() + v.len()).sum()
}

/// Reduces an arbitrary string to a safe single path component.
pub(crate) fn sanitize_path_component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    if cleaned.is_empty() {
        "default".to_owned()
    } else {
        cleaned
    }
}

fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tg-adw-webapp-storage-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn save_get_clear_roundtrip() {
        let root = temp_root("roundtrip");
        let storage = WebAppStorage::new(&root, "42", 1000);

        assert_eq!(storage.get(StorageKind::Device, "a"), Ok(None));
        storage.save(StorageKind::Device, "a", Some("1")).unwrap();
        storage.save(StorageKind::Device, "b", Some("2")).unwrap();
        assert_eq!(storage.get(StorageKind::Device, "a"), Ok(Some("1".into())));

        // `None` removes a single key.
        storage.save(StorageKind::Device, "a", None).unwrap();
        assert_eq!(storage.get(StorageKind::Device, "a"), Ok(None));
        assert_eq!(storage.len(StorageKind::Device), 1);

        storage.clear(StorageKind::Device).unwrap();
        assert_eq!(storage.len(StorageKind::Device), 0);
        // Clearing an empty area is fine.
        storage.clear(StorageKind::Device).unwrap();

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn device_and_secure_areas_are_independent() {
        let root = temp_root("areas");
        let storage = WebAppStorage::new(&root, "42", 1000);

        storage.save(StorageKind::Device, "k", Some("device")).unwrap();
        storage.save(StorageKind::Secure, "k", Some("secure")).unwrap();
        assert_eq!(storage.get(StorageKind::Device, "k"), Ok(Some("device".into())));
        assert_eq!(storage.get(StorageKind::Secure, "k"), Ok(Some("secure".into())));

        storage.clear(StorageKind::Secure).unwrap();
        assert_eq!(storage.get(StorageKind::Device, "k"), Ok(Some("device".into())));
        assert_eq!(storage.get(StorageKind::Secure, "k"), Ok(None));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bots_and_sessions_are_isolated() {
        let root = temp_root("isolation");
        let a = WebAppStorage::new(&root, "1", 10);
        let b = WebAppStorage::new(&root, "1", 11);
        let c = WebAppStorage::new(&root, "2", 10);

        a.save(StorageKind::Device, "k", Some("a")).unwrap();
        assert_eq!(b.get(StorageKind::Device, "k"), Ok(None));
        assert_eq!(c.get(StorageKind::Device, "k"), Ok(None));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn key_limits() {
        let root = temp_root("keys");
        let storage = WebAppStorage::new(&root, "1", 1);

        assert_eq!(
            storage.save(StorageKind::Device, "", Some("x")),
            Err(StorageError::KeyInvalid)
        );
        assert_eq!(storage.get(StorageKind::Device, ""), Err(StorageError::KeyInvalid));

        let longest = "k".repeat(MAX_KEY_BYTES);
        storage.save(StorageKind::Device, &longest, Some("x")).unwrap();
        let too_long = "k".repeat(MAX_KEY_BYTES + 1);
        assert_eq!(
            storage.save(StorageKind::Device, &too_long, Some("x")),
            Err(StorageError::KeyInvalid)
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn value_and_key_count_limits() {
        let root = temp_root("quota");
        let storage = WebAppStorage::new(&root, "1", 1);

        let max_value = "v".repeat(MAX_SECURE_VALUE_BYTES);
        storage.save(StorageKind::Secure, "ok", Some(&max_value)).unwrap();
        let big_value = "v".repeat(MAX_SECURE_VALUE_BYTES + 1);
        assert_eq!(
            storage.save(StorageKind::Secure, "big", Some(&big_value)),
            Err(StorageError::QuotaExceeded)
        );

        // Fill the device area up to the key limit.
        for i in 0..MAX_KEYS {
            storage.save(StorageKind::Device, &format!("key{i}"), Some("v")).unwrap();
        }
        assert_eq!(
            storage.save(StorageKind::Device, "one-too-many", Some("v")),
            Err(StorageError::QuotaExceeded)
        );
        // Overwriting an existing key and removing keys still works at the limit.
        storage.save(StorageKind::Device, "key0", Some("changed")).unwrap();
        storage.save(StorageKind::Device, "key1", None).unwrap();
        storage.save(StorageKind::Device, "one-more", Some("v")).unwrap();
        assert_eq!(storage.len(StorageKind::Device), MAX_KEYS);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn persists_across_instances_with_private_permissions() {
        let root = temp_root("persist");
        {
            let storage = WebAppStorage::new(&root, "7", 99);
            storage.save(StorageKind::Secure, "token", Some("s3cret")).unwrap();
            storage.save(StorageKind::Device, "theme", Some("dark ✓")).unwrap();
        }

        let reopened = WebAppStorage::new(&root, "7", 99);
        assert_eq!(reopened.get(StorageKind::Secure, "token"), Ok(Some("s3cret".into())));
        assert_eq!(reopened.get(StorageKind::Device, "theme"), Ok(Some("dark ✓".into())));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(reopened.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // No leftover temp file.
        assert!(!reopened.path().with_extension("json.tmp").exists());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_file_returns_error_without_wiping_disk() {
        let root = temp_root("corrupt");
        let storage = WebAppStorage::new(&root, "1", 1);
        storage.save(StorageKind::Device, "a", Some("1")).unwrap();
        let corrupt_payload = b"{ not json";
        fs::write(storage.path(), corrupt_payload).unwrap();

        assert_eq!(
            storage.get(StorageKind::Device, "a"),
            Err(StorageError::UnknownError)
        );
        assert_eq!(
            storage.save(StorageKind::Device, "b", Some("2")),
            Err(StorageError::UnknownError)
        );
        assert_eq!(
            storage.clear(StorageKind::Device),
            Err(StorageError::UnknownError)
        );
        assert_eq!(fs::read(storage.path()).unwrap(), corrupt_payload);

        // Valid JSON that is not an object is also treated as corrupt and left intact.
        fs::write(storage.path(), b"null").unwrap();
        assert_eq!(
            storage.get(StorageKind::Device, "a"),
            Err(StorageError::UnknownError)
        );
        assert_eq!(fs::read(storage.path()).unwrap(), b"null");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn concurrent_writes_preserve_all_keys() {
        let root = temp_root("concurrent");
        let threads = 8;
        let keys_per_thread = 15;

        std::thread::scope(|scope| {
            for t in 0..threads {
                let root = &root;
                scope.spawn(move || {
                    let storage = WebAppStorage::new(root, "42", 1000);
                    for i in 0..keys_per_thread {
                        storage
                            .save(
                                StorageKind::Device,
                                &format!("t{t}_k{i}"),
                                Some(&format!("v{t}_{i}")),
                            )
                            .unwrap();
                    }
                });
            }
        });

        let storage = WebAppStorage::new(&root, "42", 1000);
        assert_eq!(storage.len(StorageKind::Device), threads * keys_per_thread);
        for t in 0..threads {
            for i in 0..keys_per_thread {
                assert_eq!(
                    storage.get(StorageKind::Device, &format!("t{t}_k{i}")),
                    Ok(Some(format!("v{t}_{i}")))
                );
            }
        }

        // No leftover temporary files remain in the storage directory.
        let parent = storage.path().parent().unwrap();
        let leftover_tmp = fs::read_dir(parent)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("tmp"));
        assert!(!leftover_tmp);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn session_key_cannot_escape_root() {
        let root = temp_root("escape");
        let storage = WebAppStorage::new(&root, "../../etc", 5);
        assert!(storage.path().starts_with(&root));
        assert_eq!(sanitize_path_component(""), "default");
        assert_eq!(sanitize_path_component("a/b"), "a_b");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn restore_is_unavailable() {
        let storage = WebAppStorage::new(&temp_root("restore"), "1", 1);
        assert_eq!(storage.restore("k"), Err(StorageError::RestoreUnavailable));
        assert_eq!(StorageError::RestoreUnavailable.code(), "RESTORE_UNAVAILABLE");
    }
}
