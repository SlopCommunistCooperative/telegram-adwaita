// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` and `tdlib-rs` projects.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
pub mod build;
#[cfg(not(feature = "build-script"))]
mod generated;
#[cfg(not(feature = "build-script"))]
mod observer;
#[cfg(not(feature = "build-script"))]
mod tdjson;

#[cfg(not(feature = "build-script"))]
pub use generated::{enums, functions, types};
#[cfg(not(feature = "build-script"))]
pub use tdjson::{set_transport, Transport};

#[cfg(not(feature = "build-script"))]
use enums::Update;
#[cfg(not(feature = "build-script"))]
use once_cell::sync::Lazy;
#[cfg(not(feature = "build-script"))]
use serde_json::Value;
#[cfg(not(feature = "build-script"))]
use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(not(feature = "build-script"))]
static EXTRA_COUNTER: AtomicU32 = AtomicU32::new(0);
#[cfg(not(feature = "build-script"))]
static OBSERVER: Lazy<observer::Observer> = Lazy::new(observer::Observer::new);

#[cfg(not(feature = "build-script"))]
/// Create a TdLib client returning its id. Note that to start receiving
/// updates for a client you need to send at least a request with it first.
pub fn create_client() -> i32 {
    tdjson::create_client()
}

#[cfg(not(feature = "build-script"))]
/// Sends a synchronous fire-and-forget `close` request to a TDLib client so it can
/// tear down its network sockets and flush its database before process exit.
pub fn send_close(client_id: i32) {
    tdjson::send(client_id, r#"{"@type":"close"}"#.to_string());
}

#[cfg(not(feature = "build-script"))]
/// Receive a single update or response from TdLib. If it's an update, it
/// returns a tuple with the `Update` and the associated `client_id`.
/// Note that to start receiving updates for a client you need to send
/// at least a request with it first.
pub fn receive() -> Option<(Update, i32)> {
    receive_timeout(2.0)
}

#[cfg(not(feature = "build-script"))]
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

#[cfg(not(feature = "build-script"))]
pub(crate) async fn send_request(client_id: i32, mut request: Value) -> Value {
    let extra = EXTRA_COUNTER.fetch_add(1, Ordering::Relaxed);
    request["@extra"] = Value::from(extra);

    let (receiver, mut guard) = OBSERVER.subscribe(extra);
    tdjson::send(client_id, request.to_string());

    let result = receiver.await;
    guard.disarm();
    result.unwrap_or_else(|_| {
        serde_json::json!({
            "@type": "error",
            "code": -1,
            "message": "TDLib response channel closed"
        })
    })
}
