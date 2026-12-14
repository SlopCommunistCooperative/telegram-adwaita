// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` and `tdlib-rs` projects.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
mod generated;
mod observer;
mod tdjson;

pub use generated::{enums, functions, types};

use enums::Update;
use once_cell::sync::Lazy;
use serde_json::Value;
use std::sync::atomic::{AtomicU32, Ordering};

static EXTRA_COUNTER: AtomicU32 = AtomicU32::new(0);
static OBSERVER: Lazy<observer::Observer> = Lazy::new(observer::Observer::new);

/// Create a TdLib client returning its id. Note that to start receiving
/// updates for a client you need to send at least a request with it first.
pub fn create_client() -> i32 {
    tdjson::create_client()
}

/// Sends a synchronous fire-and-forget `close` request to a TDLib client so it can
/// tear down its network sockets and flush its database before process exit.
pub fn send_close(client_id: i32) {
    tdjson::send(client_id, r#"{"@type":"close"}"#.to_string());
}

/// Receive a single update or response from TdLib. If it's an update, it
/// returns a tuple with the `Update` and the associated `client_id`.
/// Note that to start receiving updates for a client you need to send
/// at least a request with it first.
pub fn receive() -> Option<(Update, i32)> {
    receive_timeout(2.0)
}

/// Receive a single update or response from TdLib with a configurable timeout (seconds).
pub fn receive_timeout(timeout: f64) -> Option<(Update, i32)> {
    let response = tdjson::receive(timeout);
    if let Some(response_str) = response {
        let response: Value = match serde_json::from_str(&response_str) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("Failed to parse TDLib JSON response: {e}");
                return None;
            }
        };

        match response.get("@extra") {
            Some(_) => {
                OBSERVER.notify(response);
            }
            None => {
                let Some(client_id) = response["@client_id"].as_i64() else {
                    log::warn!("Received TDLib response without @client_id: {response_str}");
                    return None;
                };
                let client_id = client_id as i32;
                match serde_json::from_value(response) {
                    Ok(update) => {
                        return Some((update, client_id));
                    }
                    Err(e) => {
                        log::warn!("Received an unknown response: {response_str}\nReason: {e}");
                    }
                }
            }
        }
    }

    None
}

pub(crate) async fn send_request(client_id: i32, mut request: Value) -> Value {
    let extra = EXTRA_COUNTER.fetch_add(1, Ordering::Relaxed);
    request["@extra"] = serde_json::to_value(extra).unwrap();

    let receiver = OBSERVER.subscribe(extra);
    tdjson::send(client_id, request.to_string());

    receiver.await.unwrap_or_else(|_| {
        serde_json::json!({
            "@type": "error",
            "code": -1,
            "message": "TDLib response channel closed"
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gift_deserializes_without_background_field() {
        let json = serde_json::json!({
            "@type": "gift",
            "id": "1234567890",
            "publisher_chat_id": 0,
            "sticker": {
                "@type": "sticker",
                "id": "1",
                "set_id": "2",
                "width": 512,
                "height": 512,
                "emoji": "🎁",
                "format": { "@type": "stickerFormatWebp" },
                "full_type": { "@type": "stickerFullTypeRegular" },
                "sticker": {
                    "@type": "file",
                    "id": 10,
                    "size": 100,
                    "expected_size": 100,
                    "local": {
                        "@type": "localFile",
                        "path": "",
                        "can_be_downloaded": true,
                        "can_be_deleted": false,
                        "is_downloading_active": false,
                        "is_downloading_completed": false,
                        "download_offset": 0,
                        "downloaded_prefix_size": 0,
                        "downloaded_size": 0
                    },
                    "remote": {
                        "@type": "remoteFile",
                        "id": "abc",
                        "unique_id": "def",
                        "is_uploading_active": false,
                        "is_uploading_completed": true,
                        "uploaded_size": 100
                    }
                }
            },
            "star_count": 25,
            "default_sell_star_count": 21,
            "upgrade_star_count": 0,
            "upgrade_variant_count": 0,
            "has_colors": false,
            "is_for_birthday": false,
            "is_premium": false,
            "next_send_date": 0,
            "first_send_date": 0,
            "last_send_date": 0
        });

        let gift: types::Gift =
            serde_json::from_value(json).expect("Gift without `background` must deserialize");
        assert_eq!(gift.id, 1234567890);
        assert!(gift.background.is_none());
    }

    #[test]
    fn gift_deserializes_with_null_and_missing_defaultable_fields() {
        let json = serde_json::json!({
            "@type": "gift",
            "id": "42",
            "sticker": {
                "@type": "sticker",
                "format": { "@type": "stickerFormatWebp" },
                "full_type": { "@type": "stickerFullTypeRegular" },
                "sticker": { "@type": "file" }
            },
            "background": null
        });

        let gift: types::Gift = serde_json::from_value(json)
            .expect("Gift with null background and omitted defaultable fields must deserialize");
        assert_eq!(gift.id, 42);
        assert!(gift.background.is_none());
    }
}
