//! Pure (GTK/WebKit independent) helpers of the Telegram Mini Apps JS bridge.
//!
//! Everything in here is plain data in / plain data out so it can be unit-tested without a
//! display: message parsing, `receiveEvent` script generation, theme palettes, color and
//! button parameter parsing, popup validation, storage event routing and URL helpers.

// Consumed by `web_app_window` (only compiled with the `webapps` feature).
#![allow(dead_code)]

use std::path::Path;
use std::path::PathBuf;

use serde_json::json;
use serde_json::Map;
use serde_json::Value;

use crate::web_app_storage::StorageKind;
use crate::web_app_storage::StorageError;
use crate::web_app_storage::WebAppStorage;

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
pub(crate) struct Rgb(pub(crate) u8, pub(crate) u8, pub(crate) u8);

impl Rgb {
    pub(crate) const fn from_u32(rgb: u32) -> Self {
        Self((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    pub(crate) fn to_i32(self) -> i32 {
        ((self.0 as i32) << 16) | ((self.1 as i32) << 8) | self.2 as i32
    }

    pub(crate) fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// Parses `#rgb`, `#rrggbb` and `#rrggbbaa` (alpha is dropped).
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#')?;
        if !hex.is_ascii() {
            return None;
        }

        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        let nibble = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|n| n * 17);

        match hex.len() {
            3 => Some(Self(nibble(0)?, nibble(1)?, nibble(2)?)),
            6 | 8 => Some(Self(byte(0)?, byte(2)?, byte(4)?)),
            _ => None,
        }
    }

    /// Relative luminance in `0.0..=1.0` (Rec. 709 weights on gamma-encoded values, same as
    /// Unigram).
    pub(crate) fn luminance(self) -> f64 {
        0.2126 * (self.0 as f64 / 255.0)
            + 0.7152 * (self.1 as f64 / 255.0)
            + 0.0722 * (self.2 as f64 / 255.0)
    }

    pub(crate) fn is_light(self) -> bool {
        self.luminance() > 0.5
    }

    /// Black or white, whichever is readable on this color.
    pub(crate) fn contrast_foreground(self) -> Self {
        if self.is_light() {
            Self(0, 0, 0)
        } else {
            Self(255, 255, 255)
        }
    }
}

/// The theme colors announced to a Mini App.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThemePalette {
    pub(crate) bg: Rgb,
    pub(crate) text: Rgb,
    pub(crate) hint: Rgb,
    pub(crate) link: Rgb,
    pub(crate) button: Rgb,
    pub(crate) button_text: Rgb,
    pub(crate) secondary_bg: Rgb,
    pub(crate) header_bg: Rgb,
    pub(crate) bottom_bar_bg: Rgb,
    pub(crate) accent_text: Rgb,
    pub(crate) section_bg: Rgb,
    pub(crate) section_header_text: Rgb,
    pub(crate) section_separator: Rgb,
    pub(crate) subtitle_text: Rgb,
    pub(crate) destructive_text: Rgb,
}

impl ThemePalette {
    /// Adwaita light palette.
    pub(crate) const fn light() -> Self {
        Self {
            bg: Rgb::from_u32(0xfafafb),
            text: Rgb::from_u32(0x2e2e32),
            hint: Rgb::from_u32(0x77767b),
            link: Rgb::from_u32(0x1c71d8),
            button: Rgb::from_u32(0x3584e4),
            button_text: Rgb::from_u32(0xffffff),
            secondary_bg: Rgb::from_u32(0xebebed),
            header_bg: Rgb::from_u32(0xebebed),
            bottom_bar_bg: Rgb::from_u32(0xfafafb),
            accent_text: Rgb::from_u32(0x1a5fb4),
            section_bg: Rgb::from_u32(0xffffff),
            section_header_text: Rgb::from_u32(0x1a5fb4),
            section_separator: Rgb::from_u32(0xdeddda),
            subtitle_text: Rgb::from_u32(0x77767b),
            destructive_text: Rgb::from_u32(0xc01c28),
        }
    }

    /// Adwaita dark palette.
    pub(crate) const fn dark() -> Self {
        Self {
            bg: Rgb::from_u32(0x242424),
            text: Rgb::from_u32(0xffffff),
            hint: Rgb::from_u32(0x9a9996),
            link: Rgb::from_u32(0x78aeed),
            button: Rgb::from_u32(0x3584e4),
            button_text: Rgb::from_u32(0xffffff),
            secondary_bg: Rgb::from_u32(0x303030),
            header_bg: Rgb::from_u32(0x303030),
            bottom_bar_bg: Rgb::from_u32(0x242424),
            accent_text: Rgb::from_u32(0x78aeed),
            section_bg: Rgb::from_u32(0x2d2d2d),
            section_header_text: Rgb::from_u32(0x78aeed),
            section_separator: Rgb::from_u32(0x444444),
            subtitle_text: Rgb::from_u32(0x9a9996),
            destructive_text: Rgb::from_u32(0xff7b63),
        }
    }

    pub(crate) const fn for_dark(is_dark: bool) -> Self {
        if is_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// Replaces the button color (e.g. with the user's accent color).
    pub(crate) fn with_button(mut self, button: Rgb) -> Self {
        self.button = button;
        self.button_text = button.contrast_foreground();
        self
    }

    /// The `theme_params` object understood by the Mini App SDK.
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "bg_color": self.bg.hex(),
            "text_color": self.text.hex(),
            "hint_color": self.hint.hex(),
            "link_color": self.link.hex(),
            "button_color": self.button.hex(),
            "button_text_color": self.button_text.hex(),
            "secondary_bg_color": self.secondary_bg.hex(),
            "header_bg_color": self.header_bg.hex(),
            "bottom_bar_bg_color": self.bottom_bar_bg.hex(),
            "accent_text_color": self.accent_text.hex(),
            "section_bg_color": self.section_bg.hex(),
            "section_header_text_color": self.section_header_text.hex(),
            "section_separator_color": self.section_separator.hex(),
            "subtitle_text_color": self.subtitle_text.hex(),
            "destructive_text_color": self.destructive_text.hex(),
        })
    }

    /// The `theme_changed` event payload.
    pub(crate) fn theme_changed_payload(&self) -> Value {
        json!({ "theme_params": self.to_json() })
    }

    /// TDLib `ThemeParameters` (colors as `0xRRGGBB` integers).
    pub(crate) fn to_tdlib(&self) -> tdlib::types::ThemeParameters {
        tdlib::types::ThemeParameters {
            background_color: self.bg.to_i32(),
            secondary_background_color: self.secondary_bg.to_i32(),
            header_background_color: self.header_bg.to_i32(),
            bottom_bar_background_color: self.bottom_bar_bg.to_i32(),
            section_background_color: self.section_bg.to_i32(),
            section_separator_color: self.section_separator.to_i32(),
            text_color: self.text.to_i32(),
            accent_text_color: self.accent_text.to_i32(),
            section_header_text_color: self.section_header_text.to_i32(),
            subtitle_text_color: self.subtitle_text.to_i32(),
            destructive_text_color: self.destructive_text.to_i32(),
            hint_color: self.hint.to_i32(),
            link_color: self.link.to_i32(),
            button_color: self.button.to_i32(),
            button_text_color: self.button_text.to_i32(),
        }
    }

    pub(crate) fn color_for_key(&self, key: &str) -> Option<Rgb> {
        match key {
            "bg_color" => Some(self.bg),
            "secondary_bg_color" => Some(self.secondary_bg),
            "bottom_bar_bg_color" => Some(self.bottom_bar_bg),
            _ => None,
        }
    }
}

/// A color requested by the Mini App: either literal or a theme key that follows theme
/// changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ColorSpec {
    Rgb(Rgb),
    Key(String),
}

impl ColorSpec {
    pub(crate) fn resolve(&self, palette: &ThemePalette) -> Option<Rgb> {
        match self {
            Self::Rgb(rgb) => Some(*rgb),
            Self::Key(key) => palette.color_for_key(key),
        }
    }
}

/// Parses the payload of `web_app_set_{header,background,bottom_bar}_color`.
/// `None` means "reset to the default".
pub(crate) fn parse_color_spec(data: &Value) -> Option<ColorSpec> {
    if let Some(color) = data.get("color").and_then(Value::as_str) {
        return Rgb::parse(color).map(ColorSpec::Rgb);
    }
    if let Some(key) = data.get("color_key").and_then(Value::as_str) {
        return ThemePalette::light().color_for_key(key).map(|_| ColorSpec::Key(key.to_owned()));
    }
    None
}

/// Colors applied to the window chrome, turned into CSS scoped to one window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WindowColors {
    pub(crate) header: Option<Rgb>,
    pub(crate) background: Option<Rgb>,
    pub(crate) bottom_bar: Option<Rgb>,
    pub(crate) main_button: Option<Rgb>,
    pub(crate) main_button_text: Option<Rgb>,
    pub(crate) secondary_button: Option<Rgb>,
    pub(crate) secondary_button_text: Option<Rgb>,
}

impl WindowColors {
    /// CSS for the window carrying the style class `class` (must be `[A-Za-z0-9_-]+`).
    pub(crate) fn to_css(&self, class: &str) -> String {
        debug_assert!(class.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));

        let mut css = String::new();

        if let Some(header) = self.header {
            let fg = header.contrast_foreground();
            css += &format!(
                "window.{class} headerbar {{ background-color: {bg}; color: {fg}; \
                 --headerbar-bg-color: {bg}; --headerbar-backdrop-color: {bg}; \
                 --headerbar-fg-color: {fg}; --headerbar-shade-color: transparent; }}\n\
                 window.{class} headerbar button, window.{class} headerbar label {{ color: {fg}; }}\n",
                bg = header.hex(),
                fg = fg.hex(),
            );
        }

        if let Some(background) = self.background {
            css += &format!(
                "window.{class} .webapp-content {{ background-color: {}; }}\n",
                background.hex()
            );
        }

        if let Some(bottom) = self.bottom_bar {
            css += &format!(
                "window.{class} .webapp-bottom-bar {{ background-color: {}; }}\n",
                bottom.hex()
            );
        }

        for (selector, bg, fg) in [
            ("webapp-main-button", self.main_button, self.main_button_text),
            ("webapp-secondary-button", self.secondary_button, self.secondary_button_text),
        ] {
            if bg.is_some() || fg.is_some() {
                let mut decls = String::new();
                if let Some(bg) = bg {
                    decls += &format!("background-image: none; background-color: {}; ", bg.hex());
                }
                if let Some(fg) = fg {
                    decls += &format!("color: {}; ", fg.hex());
                }
                css += &format!("window.{class} button.{selector} {{ {decls}}}\n");
            }
        }

        css
    }
}

// ─── Bottom bar buttons ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ButtonPosition {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

impl ButtonPosition {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }
}

/// Payload of `web_app_setup_main_button` / `web_app_setup_secondary_button`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ButtonState {
    pub(crate) visible: bool,
    pub(crate) active: bool,
    pub(crate) progress: bool,
    pub(crate) text: String,
    pub(crate) color: Option<Rgb>,
    pub(crate) text_color: Option<Rgb>,
    /// Only meaningful for the secondary button.
    pub(crate) position: ButtonPosition,
}

impl Default for ButtonState {
    fn default() -> Self {
        Self {
            visible: false,
            active: true,
            progress: false,
            text: String::new(),
            color: None,
            text_color: None,
            position: ButtonPosition::default(),
        }
    }
}

impl ButtonState {
    pub(crate) fn parse(data: &Value) -> Self {
        let color = |key: &str| data.get(key).and_then(Value::as_str).and_then(Rgb::parse);

        Self {
            visible: data.get("is_visible").and_then(Value::as_bool).unwrap_or(false),
            active: data.get("is_active").and_then(Value::as_bool).unwrap_or(true),
            progress: data.get("is_progress_visible").and_then(Value::as_bool).unwrap_or(false),
            text: data.get("text").and_then(Value::as_str).unwrap_or_default().to_owned(),
            color: color("color"),
            text_color: color("text_color"),
            position: data
                .get("position")
                .and_then(Value::as_str)
                .and_then(ButtonPosition::parse)
                .unwrap_or_default(),
        }
    }

    /// The button is only shown if it is visible *and* has a non-blank label.
    pub(crate) fn is_shown(&self) -> bool {
        self.visible && !self.text.trim().is_empty()
    }

    /// Whether a click should currently reach the Mini App.
    pub(crate) fn is_clickable(&self) -> bool {
        self.is_shown() && self.active && !self.progress
    }
}

// ─── Popups ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupButtonKind {
    Default,
    Ok,
    Close,
    Cancel,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopupButton {
    pub(crate) id: String,
    pub(crate) kind: PopupButtonKind,
    /// Label from the Mini App (only used by `default` and `destructive` buttons).
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopupParams {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) buttons: Vec<PopupButton>,
}

pub(crate) const MAX_POPUP_BUTTONS: usize = 3;

/// Validates the payload of `web_app_open_popup`.
pub(crate) fn parse_popup(data: &Value) -> Option<PopupParams> {
    let message = data.get("message")?.as_str()?.trim();
    if message.is_empty() {
        return None;
    }

    let buttons = data.get("buttons")?.as_array()?;
    if buttons.is_empty() || buttons.len() > MAX_POPUP_BUTTONS {
        return None;
    }

    let buttons = buttons
        .iter()
        .map(|button| {
            let kind = match button.get("type").and_then(Value::as_str).unwrap_or("default") {
                "default" => PopupButtonKind::Default,
                "ok" => PopupButtonKind::Ok,
                "close" => PopupButtonKind::Close,
                "cancel" => PopupButtonKind::Cancel,
                "destructive" => PopupButtonKind::Destructive,
                _ => return None,
            };
            let text = button.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
            if matches!(kind, PopupButtonKind::Default | PopupButtonKind::Destructive)
                && text.trim().is_empty()
            {
                return None;
            }

            Some(PopupButton {
                id: button.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
                kind,
                text,
            })
        })
        .collect::<Option<Vec<_>>>()?;

    Some(PopupParams {
        title: data.get("title").and_then(Value::as_str).unwrap_or_default().to_owned(),
        message: message.to_owned(),
        buttons,
    })
}

// ─── Storage events ──────────────────────────────────────────────────────────────────────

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

/// Extracts the lowercase host of an absolute `http(s)` URL.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        host_port.split(':').next()?
    };

    if host.is_empty() {
        None
    } else {
        Some(host.to_owned())
    }
}

pub(crate) fn is_http_url(url: &str) -> bool {
    url_host(url).is_some()
}

/// `t.me` and its aliases (and their subdomains).
pub(crate) fn is_telegram_link(url: &str) -> bool {
    match url_host(url) {
        Some(host) => ["t.me", "telegram.me", "telegram.dog"]
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}"))),
        None => false,
    }
}

/// Builds the `https://t.me/…` link for `web_app_open_tg_link`'s `path_full`.
pub(crate) fn tg_link_from_path(path_full: &str) -> Option<String> {
    let path = path_full.trim();
    if !path.starts_with('/') || path.starts_with("//") || path.chars().any(char::is_control) {
        return None;
    }
    Some(format!("https://t.me{path}"))
}

/// Reduces a Mini App supplied file name to a harmless single path component.
pub(crate) fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();

    if cleaned.is_empty() {
        "file".to_owned()
    } else {
        cleaned.chars().take(200).collect()
    }
}

/// What to do with a navigation requested by the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NavigationDecision {
    /// Let WebKit proceed.
    Allow,
    /// Cancel and open the link inside the application.
    OpenTelegram(String),
    /// Cancel and open the link in the system browser.
    OpenExternal(String),
    /// Cancel silently.
    Block,
}

/// Decides how to treat a navigation to `uri`. `new_window` is `true` for `window.open` /
/// `target=_blank` style navigations.
pub(crate) fn classify_navigation(uri: &str, new_window: bool) -> NavigationDecision {
    let lower = uri.trim().to_ascii_lowercase();

    if lower.starts_with("tg:") || is_telegram_link(uri) {
        return NavigationDecision::OpenTelegram(uri.trim().to_owned());
    }

    if is_http_url(uri) {
        return if new_window {
            NavigationDecision::OpenExternal(uri.trim().to_owned())
        } else {
            NavigationDecision::Allow
        };
    }

    if !new_window && (lower.starts_with("about:") || lower.starts_with("blob:")) {
        return NavigationDecision::Allow;
    }

    NavigationDecision::Block
}

/// Escapes `_` so that Adwaita does not treat it as a mnemonic marker in response labels.
pub(crate) fn escape_mnemonic(label: &str) -> String {
    label.replace('_', "__")
}

/// Returns `dir/name`, or `dir/name (1).ext`, `dir/name (2).ext`, … if that already exists.
pub(crate) fn unique_file_path(dir: &Path, file_name: &str) -> PathBuf {
    let name = sanitize_file_name(file_name);
    let candidate = dir.join(&name);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str());

    for i in 1..10_000 {
        let numbered = match ext {
            Some(ext) => format!("{stem} ({i}).{ext}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = dir.join(numbered);
        if !candidate.exists() {
            return candidate;
        }
    }

    candidate
}

// ─── Tests ───────────────────────────────────────────────────────────────────────────────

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

    // Colors & themes

    #[test]
    fn parses_colors() {
        assert_eq!(Rgb::parse("#ff8000"), Some(Rgb(255, 128, 0)));
        assert_eq!(Rgb::parse("#F80"), Some(Rgb(255, 136, 0)));
        assert_eq!(Rgb::parse(" #11223344 "), Some(Rgb(0x11, 0x22, 0x33)));
        for bad in ["", "ff8000", "#ff80", "#gggggg", "#ééé", "#1234567"] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
        assert_eq!(Rgb(1, 2, 3).hex(), "#010203");
        assert_eq!(Rgb(0x12, 0x34, 0x56).to_i32(), 0x123456);
        assert_eq!(Rgb::from_u32(0xabcdef), Rgb(0xab, 0xcd, 0xef));
    }

    #[test]
    fn contrast_foreground() {
        assert_eq!(Rgb(255, 255, 255).contrast_foreground(), Rgb(0, 0, 0));
        assert_eq!(Rgb(0, 0, 0).contrast_foreground(), Rgb(255, 255, 255));
        assert_eq!(Rgb(0x35, 0x84, 0xe4).contrast_foreground(), Rgb(255, 255, 255));
    }

    #[test]
    fn theme_json_light_vs_dark() {
        let light = ThemePalette::light().to_json();
        let dark = ThemePalette::dark().to_json();

        assert_eq!(light["bg_color"], "#fafafb");
        assert_eq!(dark["bg_color"], "#242424");
        assert_ne!(light["text_color"], dark["text_color"]);
        assert_eq!(ThemePalette::for_dark(true), ThemePalette::dark());
        assert_eq!(ThemePalette::for_dark(false), ThemePalette::light());

        for json in [&light, &dark] {
            let map = json.as_object().unwrap();
            assert_eq!(map.len(), 15);
            for key in [
                "bg_color",
                "text_color",
                "hint_color",
                "link_color",
                "button_color",
                "button_text_color",
                "secondary_bg_color",
                "header_bg_color",
                "bottom_bar_bg_color",
                "accent_text_color",
                "section_bg_color",
                "section_header_text_color",
                "section_separator_color",
                "subtitle_text_color",
                "destructive_text_color",
            ] {
                let value = map[key].as_str().unwrap_or_else(|| panic!("{key} missing"));
                assert!(Rgb::parse(value).is_some(), "{key}={value}");
            }
        }

        let payload = ThemePalette::dark().theme_changed_payload();
        assert_eq!(payload["theme_params"]["bg_color"], "#242424");
    }

    #[test]
    fn theme_tdlib_conversion() {
        let td = ThemePalette::dark().to_tdlib();
        assert_eq!(td.background_color, 0x242424);
        assert_eq!(td.text_color, 0xffffff);
        assert_eq!(td.button_color, 0x3584e4);
        assert_ne!(td, ThemePalette::light().to_tdlib());
    }

    #[test]
    fn with_button_updates_text_color() {
        let palette = ThemePalette::light().with_button(Rgb(250, 250, 100));
        assert_eq!(palette.button, Rgb(250, 250, 100));
        assert_eq!(palette.button_text, Rgb(0, 0, 0));
    }

    #[test]
    fn color_specs() {
        assert_eq!(
            parse_color_spec(&json!({"color": "#102030"})),
            Some(ColorSpec::Rgb(Rgb(0x10, 0x20, 0x30)))
        );
        assert_eq!(parse_color_spec(&json!({"color": ""})), None);
        assert_eq!(parse_color_spec(&json!({"color": "red"})), None);
        assert_eq!(parse_color_spec(&json!({})), None);
        assert_eq!(parse_color_spec(&json!({"color_key": "nope"})), None);

        let spec = parse_color_spec(&json!({"color_key": "secondary_bg_color"})).unwrap();
        assert_eq!(spec.resolve(&ThemePalette::light()), Some(ThemePalette::light().secondary_bg));
        assert_eq!(spec.resolve(&ThemePalette::dark()), Some(ThemePalette::dark().secondary_bg));
    }

    #[test]
    fn window_colors_css() {
        assert_eq!(WindowColors::default().to_css("w1"), "");

        let css = WindowColors {
            header: Some(Rgb(255, 255, 255)),
            background: Some(Rgb(1, 2, 3)),
            bottom_bar: Some(Rgb(4, 5, 6)),
            main_button: Some(Rgb(7, 8, 9)),
            main_button_text: Some(Rgb(10, 11, 12)),
            secondary_button: None,
            secondary_button_text: Some(Rgb(13, 14, 15)),
        }
        .to_css("w1");

        assert!(css.contains("window.w1 headerbar { background-color: #ffffff; color: #000000;"));
        assert!(css.contains("window.w1 .webapp-content { background-color: #010203; }"));
        assert!(css.contains("window.w1 .webapp-bottom-bar { background-color: #040506; }"));
        assert!(css.contains("button.webapp-main-button { background-image: none; background-color: #070809; color: #0a0b0c; }"));
        assert!(css.contains("button.webapp-secondary-button { color: #0d0e0f; }"));
    }

    // Buttons

    #[test]
    fn button_state_defaults_and_parsing() {
        let state = ButtonState::parse(&json!({}));
        assert!(!state.visible && state.active && !state.progress);
        assert!(!state.is_shown());

        let state = ButtonState::parse(&json!({
            "is_visible": true,
            "is_active": false,
            "is_progress_visible": true,
            "text": "  Buy  ",
            "color": "#112233",
            "text_color": "bad",
            "position": "top",
        }));
        assert!(state.is_shown());
        assert!(!state.is_clickable());
        assert_eq!(state.color, Some(Rgb(0x11, 0x22, 0x33)));
        assert_eq!(state.text_color, None);
        assert_eq!(state.position, ButtonPosition::Top);

        let blank = ButtonState::parse(&json!({"is_visible": true, "text": "   "}));
        assert!(!blank.is_shown());

        let ok = ButtonState::parse(&json!({"is_visible": true, "text": "Go"}));
        assert!(ok.is_clickable());
        assert_eq!(ok.position, ButtonPosition::Right);
    }

    // Popups

    #[test]
    fn popup_parsing() {
        let popup = parse_popup(&json!({
            "title": "T",
            "message": " Sure? ",
            "buttons": [
                {"id": "y", "type": "destructive", "text": "Delete"},
                {"id": "n", "type": "cancel"},
            ],
        }))
        .unwrap();
        assert_eq!(popup.title, "T");
        assert_eq!(popup.message, "Sure?");
        assert_eq!(popup.buttons.len(), 2);
        assert_eq!(popup.buttons[0].kind, PopupButtonKind::Destructive);
        assert_eq!(popup.buttons[1].id, "n");

        // Defaults: button type "default", missing title.
        let popup = parse_popup(&json!({"message": "m", "buttons": [{"id": "1", "text": "Go"}]})).unwrap();
        assert_eq!(popup.title, "");
        assert_eq!(popup.buttons[0].kind, PopupButtonKind::Default);
    }

    #[test]
    fn popup_validation() {
        let btn = json!({"id": "a", "type": "ok"});
        assert!(parse_popup(&json!({"message": "", "buttons": [btn]})).is_none());
        assert!(parse_popup(&json!({"message": "m"})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": []})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": [btn, btn, btn, btn]})).is_none());
        assert!(parse_popup(&json!({"message": "m", "buttons": [{"id": "a", "type": "bogus"}]})).is_none());
        // default/destructive buttons need a label.
        assert!(parse_popup(&json!({"message": "m", "buttons": [{"id": "a", "type": "default"}]})).is_none());
    }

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
        let big = "x".repeat(crate::web_app_storage::MAX_SECURE_VALUE_BYTES + 1);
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

    // URLs & files

    #[test]
    fn url_helpers() {
        assert_eq!(url_host("https://Example.com:8080/a?b#c").as_deref(), Some("example.com"));
        assert_eq!(url_host("http://user:pw@host.org/x").as_deref(), Some("host.org"));
        assert_eq!(url_host("https://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("javascript:alert(1)"), None);
        assert_eq!(url_host("file:///etc/passwd"), None);
        assert_eq!(url_host("https:///nohost"), None);

        assert!(is_http_url("https://a.b"));
        assert!(!is_http_url("ftp://a.b"));

        assert!(is_telegram_link("https://t.me/durov"));
        assert!(is_telegram_link("http://telegram.me/x"));
        assert!(is_telegram_link("https://sub.t.me/x"));
        assert!(!is_telegram_link("https://evilt.me/x"));
        assert!(!is_telegram_link("https://t.me.evil.com/x"));
        assert!(!is_telegram_link("tg://resolve?domain=x"));
    }

    #[test]
    fn tg_links() {
        assert_eq!(tg_link_from_path("/durov").as_deref(), Some("https://t.me/durov"));
        assert_eq!(
            tg_link_from_path("/bot?start=abc").as_deref(),
            Some("https://t.me/bot?start=abc")
        );
        assert_eq!(tg_link_from_path("durov"), None);
        assert_eq!(tg_link_from_path("//evil.com"), None);
        assert_eq!(tg_link_from_path("/a\nb"), None);
        assert_eq!(tg_link_from_path(""), None);
    }

    #[test]
    fn file_name_sanitizing() {
        assert_eq!(sanitize_file_name("report.pdf"), "report.pdf");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_file_name("a\u{0}b\nc.txt"), "abc.txt");
        assert_eq!(sanitize_file_name(""), "file");
        assert_eq!(sanitize_file_name("/"), "file");
        assert_eq!(sanitize_file_name(&"a".repeat(500)).len(), 200);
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

    #[test]
    fn navigation_classification() {
        use NavigationDecision::*;
        assert_eq!(classify_navigation("https://app.example/x", false), Allow);
        assert_eq!(
            classify_navigation("https://app.example/x", true),
            OpenExternal("https://app.example/x".into())
        );
        assert_eq!(
            classify_navigation("https://t.me/bot?start=1", false),
            OpenTelegram("https://t.me/bot?start=1".into())
        );
        assert_eq!(
            classify_navigation("tg://resolve?domain=x", false),
            OpenTelegram("tg://resolve?domain=x".into())
        );
        assert_eq!(classify_navigation("about:blank", false), Allow);
        assert_eq!(classify_navigation("blob:https://a.b/uuid", false), Allow);
        assert_eq!(classify_navigation("about:blank", true), Block);
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "ftp://a.b", "mailto:a@b.c", ""] {
            assert_eq!(classify_navigation(bad, false), Block, "{bad}");
            assert_eq!(classify_navigation(bad, true), Block, "{bad}");
        }
    }

    #[test]
    fn mnemonics_are_escaped() {
        assert_eq!(escape_mnemonic("snake_case_label"), "snake__case__label");
        assert_eq!(escape_mnemonic("plain"), "plain");
    }

    #[test]
    fn unique_paths() {
        let dir = std::env::temp_dir().join(format!("tg-adw-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a (1).txt"));
        std::fs::write(dir.join("a (1).txt"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a (2).txt"));
        std::fs::write(dir.join("noext"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "noext"), dir.join("noext (1)"));
        // Traversal attempts stay inside `dir`.
        assert_eq!(unique_file_path(&dir, "../../evil"), dir.join("evil"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
