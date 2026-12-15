use serde_json::json;
use serde_json::Map;
use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use super::*;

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

}
