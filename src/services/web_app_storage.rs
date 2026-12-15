// The public API is consumed by `ui::session::content::web_app_window`.
#![allow(dead_code)]

use std::ops::Deref;
use std::path::Path;

pub(crate) use tg_storage::web_app_storage::sanitize_path_component;
pub(crate) use tg_storage::web_app_storage::StorageError;
pub(crate) use tg_storage::web_app_storage::StorageKind;
pub(crate) use tg_storage::web_app_storage::MAX_DEVICE_TOTAL_BYTES;
pub(crate) use tg_storage::web_app_storage::MAX_KEYS;
pub(crate) use tg_storage::web_app_storage::MAX_KEY_BYTES;
pub(crate) use tg_storage::web_app_storage::MAX_SECURE_VALUE_BYTES;

/// Handle to the storage file of one bot in one session.
#[derive(Debug, Clone)]
pub(crate) struct WebAppStorage(tg_storage::web_app_storage::WebAppStorage);

impl WebAppStorage {
    /// Opens the storage of `bot_user_id` below `root` (usually `<data_dir>/webapps`).
    pub(crate) fn new(root: &Path, session_key: &str, bot_user_id: i64) -> Self {
        Self(tg_storage::web_app_storage::WebAppStorage::new(
            root,
            session_key,
            bot_user_id,
        ))
    }

    /// Opens the storage below the application data directory.
    pub(crate) fn for_bot(session_key: &str, bot_user_id: i64) -> Self {
        Self::new(
            &crate::utils::data_dir().join("webapps"),
            session_key,
            bot_user_id,
        )
    }
}

impl Deref for WebAppStorage {
    type Target = tg_storage::web_app_storage::WebAppStorage;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
