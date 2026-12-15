use serde_json::json;
use serde_json::Value;

/// Name of the WebKit script message handler JS posts to.
pub(crate) const MESSAGE_HANDLER: &str = "telegramWebview";

/// Largest bridge message (in bytes) we are willing to parse.
pub(crate) const MAX_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

/// Injected at document start into the top frame. The official `telegram-web-app.js` looks
/// for `window.TelegramWebviewProxy.postEvent(eventType, eventData)` where `eventData` is a
/// JSON string.
pub(crate) const PROXY_SCRIPT: &str = "window.TelegramWebviewProxy = { \
postEvent: function(eventType, eventData) { \
window.webkit.messageHandlers.telegramWebview.postMessage(\
JSON.stringify({ eventType: eventType, eventData: eventData })); } };";

// ─── JS → Rust ───────────────────────────────────────────────────────────────────────────

/// One event sent by the Mini App through `TelegramWebviewProxy.postEvent`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BridgeMessage {
    pub(crate) event_type: String,
    /// Parsed event payload. An absent/empty payload becomes an empty JSON object.
    pub(crate) data: Value,
}

impl BridgeMessage {
    pub(crate) fn str(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(Value::as_str)
    }

    pub(crate) fn bool(&self, key: &str) -> Option<bool> {
        self.data.get(key).and_then(Value::as_bool)
    }
}

/// Parses the string posted by [`PROXY_SCRIPT`].
///
/// The `eventData` field is normally itself a JSON *string* (the SDK stringifies it) but a
/// plain JSON value is accepted as well. Malformed input yields `None`; it is never trusted.
pub(crate) fn parse_bridge_message(raw: &str) -> Option<BridgeMessage> {
    if raw.len() > MAX_MESSAGE_BYTES {
        return None;
    }

    let mut root = match serde_json::from_str::<Value>(raw).ok()? {
        Value::Object(map) => map,
        _ => return None,
    };

    let event_type = match root.remove("eventType") {
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => s,
        _ => return None,
    };

    let data = match root.remove("eventData") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::String(s)) => {
            if s.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                match serde_json::from_str::<Value>(&s).ok()? {
                    Value::Null => Value::Object(Map::new()),
                    other => other,
                }
            }
        }
        Some(other) => other,
    };

    Some(BridgeMessage { event_type, data })
}

// ─── Rust → JS ───────────────────────────────────────────────────────────────────────────

/// Serializes a value as a JavaScript expression that cannot break out of its literal
/// (quotes, backslashes and control characters are escaped by JSON; U+2028/2029 are escaped
/// additionally for pre-ES2019 engines).
fn js_literal(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".to_owned())
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Builds the script delivering an event to `Telegram.WebView.receiveEvent`.
pub(crate) fn receive_event_script(event_type: &str, data: &Value) -> String {
    format!(
        "window.Telegram&&window.Telegram.WebView&&window.Telegram.WebView.receiveEvent({},{});",
        js_literal(&Value::String(event_type.to_owned())),
        js_literal(data),
    )
}

// ─── Colors & theme ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]

/// reply never hang. Returns `(event_type, payload)`.
pub(crate) fn unsupported_feature_response(event_type: &str) -> Option<(&'static str, Value)> {
    Some(match event_type {
        "web_app_start_accelerometer" => ("accelerometer_failed", json!({ "error": "UNSUPPORTED" })),
        "web_app_start_gyroscope" => ("gyroscope_failed", json!({ "error": "UNSUPPORTED" })),
        "web_app_start_device_orientation" => {
            ("device_orientation_failed", json!({ "error": "UNSUPPORTED" }))
        }
        "web_app_biometry_get_info" | "web_app_biometry_request_access" => {
            ("biometry_info_received", json!({ "available": false }))
        }
        "web_app_biometry_request_auth" => ("biometry_auth_requested", json!({ "status": "failed" })),
        "web_app_biometry_update_token" => ("biometry_token_updated", json!({ "status": "failed" })),
        "web_app_check_location" => ("location_checked", json!({ "available": false })),
        "web_app_request_location" => ("location_requested", json!({ "available": false })),
        "web_app_check_home_screen" => ("home_screen_checked", json!({ "status": "unsupported" })),
        "web_app_add_to_home_screen" => ("home_screen_failed", json!({ "error": "UNSUPPORTED" })),
        "web_app_set_emoji_status" => ("emoji_status_failed", json!({ "error": "UNSUPPORTED" })),
        "web_app_send_prepared_message" => {
            ("prepared_message_failed", json!({ "error": "UNSUPPORTED" }))
        }
        _ => return None,
    })
}

/// Events the desktop client deliberately ignores (haptics, keyboard, orientation, …).
pub(crate) fn is_ignored_event(event_type: &str) -> bool {
    matches!(
        event_type,
        "iframe_ready"
            | "iframe_will_reload"
            | "web_app_expand"
            | "web_app_trigger_haptic_feedback"
            | "web_app_hide_keyboard"
            | "web_app_setup_swipe_behavior"
            | "web_app_toggle_orientation_lock"
            | "web_app_biometry_open_settings"
            | "web_app_open_location_settings"
            | "web_app_stop_accelerometer"
            | "web_app_stop_gyroscope"
            | "web_app_stop_device_orientation"
            | "web_app_switch_inline_query"
            | "web_app_share_to_story"
    )
}

// ─── Viewport events ─────────────────────────────────────────────────────────────────────

pub(crate) fn viewport_payload(width: f64, height: f64, stable: bool) -> Value {
    json!({
        "height": height.max(0.0),
        "width": width.max(0.0),
        "is_expanded": true,
        "is_state_stable": stable,
    })
}

pub(crate) fn zero_insets_payload() -> Value {
    json!({ "top": 0, "right": 0, "bottom": 0, "left": 0 })
}

// ─── URLs & files ────────────────────────────────────────────────────────────────────────


#[cfg(test)]
mod tests {
    use super::*;

    // Bridge message parsing

    #[test]
    fn parses_string_encoded_event_data() {
        let raw = r#"{"eventType":"web_app_setup_main_button","eventData":"{\"is_visible\":true,\"text\":\"Pay\"}"}"#;
        let msg = parse_bridge_message(raw).unwrap();
        assert_eq!(msg.event_type, "web_app_setup_main_button");
        assert_eq!(msg.bool("is_visible"), Some(true));
        assert_eq!(msg.str("text"), Some("Pay"));
    }

    #[test]
    fn parses_object_and_missing_event_data() {
        let msg = parse_bridge_message(r#"{"eventType":"a","eventData":{"x":1}}"#).unwrap();
        assert_eq!(msg.data["x"], 1);

        for raw in [
            r#"{"eventType":"web_app_ready"}"#,
            r#"{"eventType":"web_app_ready","eventData":""}"#,
            r#"{"eventType":"web_app_ready","eventData":"  "}"#,
            r#"{"eventType":"web_app_ready","eventData":null}"#,
            r#"{"eventType":"web_app_ready","eventData":"null"}"#,
        ] {
            let msg = parse_bridge_message(raw).unwrap();
            assert_eq!(msg.event_type, "web_app_ready");
            assert_eq!(msg.data, json!({}), "{raw}");
        }
    }

    #[test]
    fn rejects_malformed_messages() {
        for raw in [
            "",
            "not json",
            "[]",
            "42",
            r#"{"eventData":"{}"}"#,
            r#"{"eventType":"","eventData":"{}"}"#,
            r#"{"eventType":5}"#,
            r#"{"eventType":"a","eventData":"{broken"}"#,
        ] {
            assert_eq!(parse_bridge_message(raw), None, "{raw}");
        }

        let huge = format!(r#"{{"eventType":"a","eventData":"{}"}}"#, "x".repeat(MAX_MESSAGE_BYTES));
        assert_eq!(parse_bridge_message(&huge), None);
        let long_type = format!(r#"{{"eventType":"{}"}}"#, "a".repeat(129));
        assert_eq!(parse_bridge_message(&long_type), None);
    }

    // receiveEvent script generation

    #[test]
    fn receive_event_script_shape() {
        let script = receive_event_script("viewport_changed", &json!({"height": 10.5}));
        assert_eq!(
            script,
            "window.Telegram&&window.Telegram.WebView&&window.Telegram.WebView.receiveEvent(\"viewport_changed\",{\"height\":10.5});"
        );
    }

    #[test]
    fn receive_event_script_cannot_be_injected() {
        let evil = "\");alert(1);//\\\"</script>\u{2028}\u{2029}\n'";
        let script = receive_event_script(evil, &json!({ "k": evil, (evil): [evil] }));

        // Raw line separators must never appear.
        assert!(!script.contains('\u{2028}'));
        assert!(!script.contains('\u{2029}'));
        assert!(!script.contains('\n'));

        // Extract the two literals and check that they decode to exactly the evil input, i.e.
        // that nothing leaked out of the string literals.
        let prefix = "window.Telegram&&window.Telegram.WebView&&window.Telegram.WebView.receiveEvent(";
        let inner = script
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();

        let parsed: Value = serde_json::from_str(&format!("[{inner}]")).unwrap();
        assert_eq!(parsed[0], evil);
        assert_eq!(parsed[1]["k"], evil);
        assert_eq!(parsed[1][evil][0], evil);
        assert_eq!(parsed.as_array().unwrap().len(), 2);
    }


    // Fallbacks

    #[test]
    fn desktop_fallbacks_never_hang() {
        assert_eq!(
            unsupported_feature_response("web_app_start_accelerometer"),
            Some(("accelerometer_failed", json!({"error": "UNSUPPORTED"})))
        );
        assert_eq!(
            unsupported_feature_response("web_app_start_gyroscope"),
            Some(("gyroscope_failed", json!({"error": "UNSUPPORTED"})))
        );
        assert_eq!(
            unsupported_feature_response("web_app_start_device_orientation"),
            Some(("device_orientation_failed", json!({"error": "UNSUPPORTED"})))
        );
        assert_eq!(
            unsupported_feature_response("web_app_biometry_get_info"),
            Some(("biometry_info_received", json!({"available": false})))
        );
        assert_eq!(unsupported_feature_response("web_app_ready"), None);
        assert!(is_ignored_event("web_app_trigger_haptic_feedback"));
        assert!(!is_ignored_event("web_app_close"));
    }


    #[test]
    fn viewport_payloads() {
        let v = viewport_payload(420.0, 600.0, true);
        assert_eq!(v["height"], 600.0);
        assert_eq!(v["is_state_stable"], true);
        assert_eq!(v["is_expanded"], true);
        assert_eq!(viewport_payload(-1.0, -5.0, false)["height"], 0.0);
        assert_eq!(zero_insets_payload(), json!({"top":0,"right":0,"bottom":0,"left":0}));
    }

    #[test]
    fn proxy_script_posts_to_handler() {
        assert!(PROXY_SCRIPT.contains("TelegramWebviewProxy"));
        assert!(PROXY_SCRIPT.contains(&format!("messageHandlers.{MESSAGE_HANDLER}.postMessage")));
    }

}
