//! Registers the bundled Telegram (Apple-style) color emoji font with Fontconfig
//! strictly in-process before GTK/Pango initializes its font map.
//!
//! Because Fontconfig resolves the `emoji` generic family and `Noto Color Emoji`
//! fallback to the bundled font, every GTK widget (`GtkLabel`, `GtkTextView`,
//! `GtkInscription`, Emoji Picker cells, chat bubbles, sidebar rows, inline buttons)
//! renders Telegram emoji automatically while preserving the user's native UI and
//! monospace text fonts for all non-emoji glyphs (including ASCII digits `#`, `*`, `0-9`).

use std::ffi::{c_char, c_int, c_void, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::config;

// SAFETY: `libfontconfig` is already linked dynamically by GTK4 / Pango on Linux.
#[link(name = "fontconfig")]
extern "C" {
    fn FcInit() -> c_int;
    fn FcConfigGetCurrent() -> *mut c_void;
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    fn FcConfigParseAndLoadFromMemory(
        config: *mut c_void,
        buffer: *const c_char,
        complain: c_int,
    ) -> c_int;
}

const FONTCONFIG_EMOJI_OVERRIDE_XML: &str = r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <alias>
    <family>emoji</family>
    <prefer><family>Segoe UI Emoji</family></prefer>
  </alias>
  <match target="pattern">
    <test name="family" compare="eq"><string>Noto Color Emoji</string></test>
    <edit name="family" mode="prepend" binding="strong"><string>Segoe UI Emoji</string></edit>
  </match>
  <match target="pattern">
    <test name="family" compare="eq"><string>Twemoji</string></test>
    <edit name="family" mode="prepend" binding="strong"><string>Segoe UI Emoji</string></edit>
  </match>
  <match target="pattern">
    <test name="family" compare="eq"><string>sans-serif</string></test>
    <edit name="family" mode="append"><string>Segoe UI Emoji</string></edit>
  </match>
  <match target="pattern">
    <test name="family" compare="eq"><string>monospace</string></test>
    <edit name="family" mode="append"><string>Segoe UI Emoji</string></edit>
  </match>
</fontconfig>
"#;

/// Resolves the filesystem path of the bundled `telegram-emoji.ttf` font file,
/// checking installed locations first and falling back to uninstalled build/source trees.
pub(crate) fn resolve_emoji_font_path() -> Option<PathBuf> {
    let installed = Path::new(config::EMOJI_FONT_FILE);
    if installed.is_file() {
        return Some(installed.to_path_buf());
    }

    if let Some(data_dir) = std::env::var_os("TELEGRAM_ADWAITA_DATA_DIR") {
        let candidate = PathBuf::from(data_dir)
            .join("fonts")
            .join("telegram-emoji.ttf");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            for rel in [
                "../data/fonts/telegram-emoji.ttf",
                "../../data/fonts/telegram-emoji.ttf",
                "../../../data/fonts/telegram-emoji.ttf",
            ] {
                let candidate = exe_dir.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    let cwd_candidate = Path::new("data/fonts/telegram-emoji.ttf");
    if cwd_candidate.is_file() {
        return Some(cwd_candidate.to_path_buf());
    }

    let manifest_candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/fonts/telegram-emoji.ttf");
    if manifest_candidate.is_file() {
        return Some(manifest_candidate);
    }

    None
}

/// Loads `telegram-emoji.ttf` into this process's Fontconfig configuration and
/// prioritizes it over the system emoji font. Must be called once on the main
/// thread before `adw::init()`.
pub(crate) fn register_bundled_emoji_font() {
    let Some(font_path) = resolve_emoji_font_path() else {
        log::warn!("Bundled Telegram emoji font not found; falling back to system emoji font");
        return;
    };

    let Ok(c_path) = CString::new(font_path.as_os_str().as_bytes()) else {
        log::warn!("Invalid NUL byte in emoji font path: {}", font_path.display());
        return;
    };
    let Ok(c_xml) = CString::new(FONTCONFIG_EMOJI_OVERRIDE_XML) else {
        return;
    };

    // SAFETY: Called once during single-threaded process startup before GTK/Pango
    // spawns any worker threads or reads the current FcConfig.
    unsafe {
        if FcInit() == 0 {
            log::warn!("FcInit() failed; cannot register bundled Telegram emoji font");
            return;
        }
        let cfg = FcConfigGetCurrent();
        if cfg.is_null() {
            log::warn!("FcConfigGetCurrent() returned NULL");
            return;
        }
        if FcConfigAppFontAddFile(cfg, c_path.as_ptr()) == 0 {
            log::warn!(
                "FcConfigAppFontAddFile failed for {}",
                font_path.display()
            );
            return;
        }
        if FcConfigParseAndLoadFromMemory(cfg, c_xml.as_ptr(), 0) == 0 {
            log::warn!("FcConfigParseAndLoadFromMemory failed for emoji font rules");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_emoji_font_is_resolvable_and_rules_valid() {
        let path = resolve_emoji_font_path();
        assert!(
            path.as_ref().is_some_and(|p| p.is_file()),
            "expected bundled data/fonts/telegram-emoji.ttf to exist"
        );
        assert!(FONTCONFIG_EMOJI_OVERRIDE_XML.contains("<family>emoji</family>"));
        assert!(FONTCONFIG_EMOJI_OVERRIDE_XML.contains("Segoe UI Emoji"));
        assert!(CString::new(FONTCONFIG_EMOJI_OVERRIDE_XML).is_ok());
    }
}
