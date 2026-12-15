//! Real-widget showcase scene orchestration and animation recording.
//!
//! Every screenshot and animation frame in this module is rendered by the real
//! production GTK 4 / Libadwaita widgets of `telegram-adwaita` (`ui::Session`,
//! `ui::Sidebar`, `ui::ChatHistory`, `ui::ChatActionBar`, `ui::InlineResultsBar`,
//! `ui::PreferencesDialog`, `ui::ChatInfoWindow`, `ui::EmojiStickerPicker`,
//! and `ui::web_app_window::WebAppWindow`).

use std::fs;
use std::path::Path;

use adw::prelude::*;

use super::assets::FILE_VOICE_DESIGN;
use super::fixtures::*;
use super::{
    capture_centered_overlay_png, capture_window_png, capture_window_with_popover_png,
    encode_frames_to_gif, present_and_settle, pump_events_ms,
};
use crate::model;
use crate::services::media_playback::{
    MediaKind, MediaPlaybackService, MediaTrack, PlaybackSnapshot,
};
use crate::ui;

pub(super) struct ShowcaseContext<'a> {
    pub(super) out_dir: &'a Path,
    pub(super) main_win: &'a adw::Window,
    pub(super) session_model: &'a model::ClientStateSession,
    pub(super) session_view: &'a ui::Session,
    pub(super) mini_app_url: &'a str,
    pub(super) voice_path: String,
}

impl ShowcaseContext<'_> {
    fn chat_history(&self) -> ui::ChatHistory {
        self.session_view.content().chat_history()
    }

    fn action_bar(&self) -> ui::ChatActionBar {
        self.chat_history().chat_action_bar()
    }

    fn set_voice_preview(&self, position_secs: i64, rate: f64, is_playing: bool) {
        let track = MediaTrack {
            kind: MediaKind::VoiceNote,
            chat_id: CHAT_DESIGN,
            message_id: MSG_DESIGN_VOICE,
            title: "Alex Rivera".into(),
            subtitle: "Voice Message".into(),
            local_path: self.voice_path.clone(),
            duration_secs: 24,
        };
        MediaPlaybackService::global().set_showcase_snapshot(PlaybackSnapshot {
            track: Some(track),
            is_playing,
            position_us: position_secs * 1_000_000,
            duration_us: 24_000_000,
            playback_rate: rate,
        });
    }

    fn clear_voice_preview(&self) {
        MediaPlaybackService::global().set_showcase_snapshot(PlaybackSnapshot::default());
    }
}

pub(super) fn run_all_scenes(ctx: &ShowcaseContext<'_>) -> anyhow::Result<()> {
    let style_manager = adw::StyleManager::default();

    // 1 & 2. Main Chat Window (Dark & Light) — Design & Engineering forum supergroup
    // with real Folders bar, Sidebar rows, MediaPlayerBar, PinnedMessageBar,
    // ForumTopicsBar, 3-photo Album collage, Apple emoji reactions, Interactive Poll,
    // Reply, and Voice Note synced with the top MediaPlayerBar.
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    ctx.main_win.set_default_size(1280, 800);
    ctx.session_view.select_chat(CHAT_DESIGN);
    ctx.set_voice_preview(11, 1.5, true);
    pump_events_ms(750);
    capture_window_png(ctx.main_win, &ctx.out_dir.join("01-main-chat-dark.png"))?;

    style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
    pump_events_ms(450);
    capture_window_png(ctx.main_win, &ctx.out_dir.join("02-main-chat-light.png"))?;

    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    ctx.clear_voice_preview();
    pump_events_ms(220);

    // 3. Bots, Inline Keyboard, @gif InlineResultsBar & ReplyKeyboard (1280x800)
    ctx.session_view.select_chat(CHAT_TRAVEL_BOT);
    pump_events_ms(450);
    let action_bar = ctx.action_bar();
    action_bar.set_reply_keyboard_revealed(true);
    action_bar.prefill_text("@gif lisbon");
    pump_events_ms(750);
    capture_window_png(
        ctx.main_win,
        &ctx.out_dir.join("03-bots-keyboards-inline-dark.png"),
    )?;
    action_bar.prefill_text("");
    action_bar.set_reply_keyboard_revealed(false);
    pump_events_ms(220);

    // 4. Real WebKitGTK 6.0 Mini App Window ("Brew & Roast") centered over TravelBuddy chat (1280x800)
    #[cfg(feature = "webapps")]
    {
        let client_id = ctx.session_model.client_id();
        let req = ui::web_app_window::WebAppRequest::new(
            client_id,
            "showcase-user",
            USER_TRAVEL_BOT,
            "Brew & Roast",
        )
        .chat_id(CHAT_TRAVEL_BOT);
        let webapp_win =
            ui::web_app_window::create_showcase_window(req, ctx.mini_app_url.to_owned());
        webapp_win.set_default_size(430, 700);
        present_and_settle(webapp_win.upcast_ref::<adw::Window>(), 1100);
        capture_centered_overlay_png(
            ctx.main_win,
            webapp_win.upcast_ref::<adw::Window>(),
            &ctx.out_dir.join("04-mini-app-webkit6-dark.png"),
        )?;
        webapp_win.close();
        pump_events_ms(140);
    }

    // 5. Real PreferencesDialog (macOS-style Settings Hub) over real dimmed Session window (1280x800)
    ctx.session_view.select_chat(CHAT_DESIGN);
    pump_events_ms(320);
    let prefs_dialog = ctx.session_view.show_preferences_dialog(None);
    pump_events_ms(450);
    capture_window_png(
        ctx.main_win,
        &ctx.out_dir.join("05-preferences-dialog-dark.png"),
    )?;
    prefs_dialog.close();
    pump_events_ms(250);

    // 6. Real ChatInfoWindow (Group Info + Verified badge + Shared Media grid tab) centered over chat (1280x800)
    if let Some(design_chat) = ctx.session_model.try_chat(CHAT_DESIGN) {
        let info_win = ui::ChatInfoWindow::new(
            &Some(ctx.main_win.clone().upcast::<gtk::Window>()),
            &design_chat,
        );
        info_win.set_default_size(560, 760);
        present_and_settle(info_win.upcast_ref::<adw::Window>(), 360);
        info_win.select_tab("media");
        pump_events_ms(550);
        capture_centered_overlay_png(
            ctx.main_win,
            info_win.upcast_ref::<adw::Window>(),
            &ctx.out_dir.join("06-chat-profile-media-dark.png"),
        )?;
        info_win.close();
        pump_events_ms(140);
    }

    // 7. Real Multi-Select Mode in ChatHistory (Elena Vance chat with 3 selected messages, 1280x800)
    ctx.session_view.select_chat(CHAT_ELENA);
    pump_events_ms(550);
    let history = ctx.chat_history();
    history.select_messages(&MSG_ELENA_SELECT_IDS);
    pump_events_ms(350);
    capture_window_png(
        ctx.main_win,
        &ctx.out_dir.join("07-multiselect-voice-recording-dark.png"),
    )?;
    history.clear_selection();
    pump_events_ms(220);

    // 8. Real Redesigned Emoji / Sticker / GIF Picker over Weekend in Lisbon (Poll + Apple color emoji, 1280x800)
    ctx.session_view.select_chat(CHAT_LISBON_TRIP);
    pump_events_ms(500);
    let action_bar = ctx.action_bar();
    if let Some(picker) = action_bar.open_showcase_emoji_picker() {
        picker.select_tab("emoji");
        pump_events_ms(550);
        let anchor = action_bar.emoji_button_widget();
        capture_window_with_popover_png(
            ctx.main_win,
            picker.upcast_ref::<gtk::Widget>(),
            anchor.upcast_ref::<gtk::Widget>(),
            &ctx.out_dir.join("08-emoji-sticker-picker-dark.png"),
        )?;
        picker.popdown();
        pump_events_ms(160);
    }

    // 9. Animation 1: Real tlottie Animated TGS Stickers inside real ChatHistory
    record_tgs_chat_animation(ctx)?;

    // 10. Animation 2: Real Interactive UI Tour across chats, MediaPlayerBar,
    // InlineResultsBar, ReplyKeyboard, Voice Recording, Multi-Select, and Light Theme
    record_real_ui_tour(ctx)?;

    Ok(())
}

fn record_tgs_chat_animation(ctx: &ShowcaseContext<'_>) -> anyhow::Result<()> {
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    ctx.main_win.set_default_size(1280, 800);
    ctx.session_view.select_chat(CHAT_SAVED);
    pump_events_ms(550);

    let frames_dir = ctx.out_dir.join(".tmp-anim-tgs");
    let _ = fs::remove_dir_all(&frames_dir);
    fs::create_dir_all(&frames_dir)?;

    let fps = 24u32;
    let total_frames = 72u32;
    for f in 0..total_frames {
        pump_events_ms(40);
        capture_window_png(ctx.main_win, &frames_dir.join(format!("frame_{f:04}.png")))?;
    }

    encode_frames_to_gif(
        &frames_dir,
        fps,
        &ctx.out_dir.join("anim-01-tgs-stickers-tlottie.gif"),
    )?;
    let _ = fs::remove_dir_all(&frames_dir);
    Ok(())
}

fn record_real_ui_tour(ctx: &ShowcaseContext<'_>) -> anyhow::Result<()> {
    let style_manager = adw::StyleManager::default();
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    ctx.main_win.set_default_size(1280, 800);
    ctx.clear_voice_preview();
    ctx.session_view.select_chat(CHAT_DESIGN);
    pump_events_ms(550);

    let frames_dir = ctx.out_dir.join(".tmp-anim-tour");
    let _ = fs::remove_dir_all(&frames_dir);
    fs::create_dir_all(&frames_dir)?;

    let fps = 24u32;
    let total_frames = 120u32;
    let inline_query = "@gif lisbon";

    for f in 0..total_frames {
        // Stage 1 (0..30): Real MediaPlayerBar advancing + speed cycling (1x -> 1.5x -> 2x)
        if f < 30 {
            let pos = 4 + (f as i64 * 12) / 30;
            let rate = if f < 10 {
                1.0
            } else if f < 20 {
                1.5
            } else {
                2.0
            };
            ctx.set_voice_preview(pos, rate, true);
        }

        // Stage 2 (30..64): Switch to TravelBuddy Bot -> type `@gif lisbon` -> InlineResultsBar + ReplyKeyboard
        if f == 30 {
            ctx.clear_voice_preview();
            ctx.session_view.select_chat(CHAT_TRAVEL_BOT);
            pump_events_ms(280);
        }
        if (32..64).contains(&f) {
            let bar = ctx.action_bar();
            let chars = ((f - 31) as usize).min(inline_query.len());
            bar.prefill_text(&inline_query[..chars]);
            if f == 46 {
                bar.set_reply_keyboard_revealed(true);
            }
        }

        // Stage 3 (64..92): Switch to Elena Vance -> Voice Recording preview -> Multi-Select bar
        if f == 64 {
            let bar = ctx.action_bar();
            bar.prefill_text("");
            bar.set_reply_keyboard_revealed(false);
            ctx.session_view.select_chat(CHAT_ELENA);
            pump_events_ms(320);
        }
        if (65..80).contains(&f) {
            let elapsed = 1 + ((f - 65) / 5) as i64;
            let phase = (f - 65) as f64 * 0.45;
            let level = 0.35 + 0.55 * ((f as f64 * 0.7).sin().abs());
            ctx.action_bar()
                .set_showcase_recording_preview(true, elapsed, phase, level);
        }
        if f == 80 {
            ctx.action_bar()
                .set_showcase_recording_preview(false, 0, 0.0, 0.0);
            ctx.chat_history().select_messages(&MSG_ELENA_SELECT_IDS);
        }

        // Stage 4 (92..120): Switch back to Design & Engineering + live Dark -> Light Adwaita theme
        if f == 92 {
            ctx.chat_history().clear_selection();
            ctx.session_view.select_chat(CHAT_DESIGN);
            pump_events_ms(260);
        }
        if f == 98 {
            style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
        }

        pump_events_ms(36);
        capture_window_png(ctx.main_win, &frames_dir.join(format!("frame_{f:04}.png")))?;
    }

    ctx.clear_voice_preview();
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);

    encode_frames_to_gif(
        &frames_dir,
        fps,
        &ctx.out_dir.join("anim-02-interactive-ui-tour.gif"),
    )?;
    let _ = fs::remove_dir_all(&frames_dir);
    Ok(())
}

pub(super) fn voice_asset_path(assets: &super::assets::ShowcaseAssets) -> String {
    assets
        .get(FILE_VOICE_DESIGN)
        .map(|a| a.path.to_string_lossy().into_owned())
        .unwrap_or_default()
}
