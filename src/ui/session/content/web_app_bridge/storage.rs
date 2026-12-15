use serde_json::json;
use serde_json::Value;

use crate::services::web_app_storage::StorageError;
use crate::services::web_app_storage::StorageKind;
use crate::services::web_app_storage::WebAppStorage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageOp {
    Save,
    Get,
    Clear,
    Restore,
}

/// Maps a `web_app_{device,secure}_storage_*` event type to its area and operation.
pub(crate) fn storage_event_kind(event_type: &str) -> Option<(StorageKind, StorageOp)> {
    Some(match event_type {
        "web_app_device_storage_save_key" => (StorageKind::Device, StorageOp::Save),
        "web_app_device_storage_get_key" => (StorageKind::Device, StorageOp::Get),
        "web_app_device_storage_clear" => (StorageKind::Device, StorageOp::Clear),
        "web_app_secure_storage_save_key" => (StorageKind::Secure, StorageOp::Save),
        "web_app_secure_storage_get_key" => (StorageKind::Secure, StorageOp::Get),
        "web_app_secure_storage_clear" => (StorageKind::Secure, StorageOp::Clear),
        "web_app_secure_storage_restore_key" => (StorageKind::Secure, StorageOp::Restore),
        _ => return None,
    })
}

/// Executes a storage request and returns the `(event_type, payload)` answer to post back.
/// Requests without a `req_id` are ignored (`None`), as in the reference clients.
pub(crate) fn handle_storage_event(
    storage: &WebAppStorage,
    kind: StorageKind,
    op: StorageOp,
    data: &Value,
) -> Option<(&'static str, Value)> {
    let req_id = data.get("req_id")?.clone();

    let (ok_event, failed_event) = match (kind, op) {
        (StorageKind::Device, StorageOp::Save) => {
            ("device_storage_key_saved", "device_storage_failed")
        }
        (StorageKind::Device, StorageOp::Get) => {
            ("device_storage_key_received", "device_storage_failed")
        }
        (StorageKind::Device, StorageOp::Clear) => {
            ("device_storage_cleared", "device_storage_failed")
        }
        (StorageKind::Secure, StorageOp::Save) => {
            ("secure_storage_key_saved", "secure_storage_failed")
        }
        (StorageKind::Secure, StorageOp::Get) => {
            ("secure_storage_key_received", "secure_storage_failed")
        }
        (StorageKind::Secure, StorageOp::Clear) => ("secure_storage_cleared", "secure_storage_failed"),
        (StorageKind::Secure, StorageOp::Restore) => {
            ("secure_storage_key_restored", "secure_storage_failed")
        }
        // The device area has no restore operation.
        (StorageKind::Device, StorageOp::Restore) => return None,
    };

    let fail = |error: StorageError| {
        (failed_event, json!({ "req_id": req_id, "error": error.code() }))
    };

    let key = data.get("key").and_then(Value::as_str);

    let answer = match op {
        StorageOp::Save => {
            let Some(key) = key else {
                return Some(fail(StorageError::KeyInvalid));
            };
            let value = match data.get("value") {
                Some(Value::String(s)) => Some(s.as_str()),
                Some(Value::Null) => None,
                _ => return Some(fail(StorageError::ValueInvalid)),
            };
            match storage.save(kind, key, value) {
                Ok(()) => (ok_event, json!({ "req_id": req_id })),
                Err(e) => fail(e),
            }
        }
        StorageOp::Get => {
            let Some(key) = key else {
                return Some(fail(StorageError::KeyInvalid));
            };
            match storage.get(kind, key) {
                Ok(value) => {
                    let mut payload = json!({ "req_id": req_id, "value": value });
                    if kind == StorageKind::Secure && value.is_none() {
                        payload["can_restore"] = Value::Bool(false);
                    }
                    (ok_event, payload)
                }
                Err(e) => fail(e),
            }
        }
        StorageOp::Clear => match storage.clear(kind) {
            Ok(()) => (ok_event, json!({ "req_id": req_id })),
            Err(e) => fail(e),
        },
        StorageOp::Restore => {
            let Some(key) = key else {
                return Some(fail(StorageError::KeyInvalid));
            };
            match storage.restore(key) {
                Ok(value) => (ok_event, json!({ "req_id": req_id, "value": value })),
                Err(e) => fail(e),
            }
        }
    };

    Some(answer)
}

// ─── Desktop fallbacks ───────────────────────────────────────────────────────────────────

/// Answers for Mini App features that do not exist on the desktop, so that apps waiting for a

#[cfg(test)]
mod tests {
    use super::*;

    // Storage events

    fn temp_storage(name: &str) -> (WebAppStorage, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "tg-adw-webapp-bridge-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        (WebAppStorage::new(&root, "1", 2), root)
    }

    #[test]
    fn storage_events_roundtrip() {
        let (storage, root) = temp_storage("events");

        let run = |event: &str, data: Value| {
            let (kind, op) = storage_event_kind(event).unwrap();
            handle_storage_event(&storage, kind, op, &data)
        };

        assert_eq!(
            run("web_app_device_storage_save_key", json!({"req_id": "r1", "key": "k", "value": "v"})),
            Some(("device_storage_key_saved", json!({"req_id": "r1"})))
        );
        assert_eq!(
            run("web_app_device_storage_get_key", json!({"req_id": 7, "key": "k"})),
            Some(("device_storage_key_received", json!({"req_id": 7, "value": "v"})))
        );
        // Missing device key: value is null, no `can_restore`.
        assert_eq!(
            run("web_app_device_storage_get_key", json!({"req_id": 8, "key": "zz"})),
            Some(("device_storage_key_received", json!({"req_id": 8, "value": null})))
        );
        // Missing secure key: carries can_restore.
        assert_eq!(
            run("web_app_secure_storage_get_key", json!({"req_id": 9, "key": "zz"})),
            Some((
                "secure_storage_key_received",
                json!({"req_id": 9, "value": null, "can_restore": false})
            ))
        );
        // `value: null` deletes.
        assert_eq!(
            run("web_app_device_storage_save_key", json!({"req_id": "r2", "key": "k", "value": null})),
            Some(("device_storage_key_saved", json!({"req_id": "r2"})))
        );
        assert_eq!(storage.get(StorageKind::Device, "k"), Ok(None));

        assert_eq!(
            run("web_app_secure_storage_clear", json!({"req_id": "c"})),
            Some(("secure_storage_cleared", json!({"req_id": "c"})))
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn storage_event_errors() {
        let (storage, root) = temp_storage("errors");
        let run = |event: &str, data: Value| {
            let (kind, op) = storage_event_kind(event).unwrap();
            handle_storage_event(&storage, kind, op, &data)
        };

        // No req_id → ignored.
        assert_eq!(run("web_app_device_storage_clear", json!({})), None);

        assert_eq!(
            run("web_app_device_storage_save_key", json!({"req_id": 1, "key": "", "value": "v"})),
            Some(("device_storage_failed", json!({"req_id": 1, "error": "KEY_INVALID"})))
        );
        assert_eq!(
            run("web_app_device_storage_get_key", json!({"req_id": 1})),
            Some(("device_storage_failed", json!({"req_id": 1, "error": "KEY_INVALID"})))
        );
        assert_eq!(
            run("web_app_secure_storage_save_key", json!({"req_id": 1, "key": "k", "value": 5})),
            Some(("secure_storage_failed", json!({"req_id": 1, "error": "VALUE_INVALID"})))
        );
        assert_eq!(
            run("web_app_secure_storage_save_key", json!({"req_id": 1, "key": "k"})),
            Some(("secure_storage_failed", json!({"req_id": 1, "error": "VALUE_INVALID"})))
        );
        let big = "x".repeat(crate::services::web_app_storage::MAX_SECURE_VALUE_BYTES + 1);
        assert_eq!(
            run("web_app_secure_storage_save_key", json!({"req_id": 1, "key": "k", "value": big})),
            Some(("secure_storage_failed", json!({"req_id": 1, "error": "QUOTA_EXCEEDED"})))
        );
        assert_eq!(
            run("web_app_secure_storage_restore_key", json!({"req_id": 3, "key": "k"})),
            Some(("secure_storage_failed", json!({"req_id": 3, "error": "RESTORE_UNAVAILABLE"})))
        );

        assert_eq!(storage_event_kind("web_app_ready"), None);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn storage_event_preserves_corrupt_file() {
        let (storage, root) = temp_storage("corrupt-event");
        std::fs::create_dir_all(storage.path().parent().unwrap()).unwrap();
        std::fs::write(storage.path(), b"{ bad json").unwrap();

        let (kind, op) = storage_event_kind("web_app_device_storage_save_key").unwrap();
        assert_eq!(
            handle_storage_event(
                &storage,
                kind,
                op,
                &json!({"req_id": "r1", "key": "k", "value": "v"}),
            ),
            Some((
                "device_storage_failed",
                json!({"req_id": "r1", "error": "UNKNOWN_ERROR"})
            ))
        );
        assert_eq!(std::fs::read(storage.path()).unwrap(), b"{ bad json");

        let _ = std::fs::remove_dir_all(root);
    }
}
