//! Offscreen/windowed GTK4 + Libadwaita showcase generator for `telegram-adwaita`.
//!
//! Invoked via `telegram-adwaita --capture-showcase <OUT_DIR>`.
//! Renders real GTK4 / Libadwaita widgets styled with the app's `style.css`,
//! real `tlottie` `.tgs` animations (`crate::services::tgs_renderer`), real 5-bit voice
//! waveforms (`crate::services::voice_recorder`), real album layouts (`album::compute_album_layout`),
//! and a real live `webkit6::WebView` Mini App (`crate::ui::session::content::web_app_bridge`).

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;

use crate::services::tgs_renderer::TgsAnimation;
use crate::ui::web_app_bridge::{self, ThemePalette};
use crate::services::voice_recorder;

fn tgs_assets_dir() -> PathBuf {
    std::env::var("TELEGRAM_TGS_FIXTURES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../_tg-refs/Unigram/Telegram/Assets"))
}

/// Entry point called from `main.rs` when `--capture-showcase <DIR>` is passed.
pub(crate) fn run_capture_showcase(out_dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(out_dir)?;

    // Register the app's own CSS and icon resource path on the default display.
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display)
            .add_resource_path("/io/github/mrcook1e/TelegramAdwaita/icons");

        let provider = gtk::CssProvider::new();
        provider.load_from_resource("/io/github/mrcook1e/TelegramAdwaita/style.css");
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let extra = gtk::CssProvider::new();
        extra.load_from_string(SHOWCASE_EXTRA_CSS);
        gtk::style_context_add_provider_for_display(
            &display,
            &extra,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
    }

    let style_manager = adw::StyleManager::default();
    let tgs_gift = load_tgs(&["Toasts/Gift.tgs"]);
    let tgs_stars = load_tgs(&["Animations/YourStars.tgs"]);
    let tgs_sent = load_tgs(&["Toasts/StarsSent.tgs"]);
    let tgs_voice = load_tgs(&["Animations/VoiceStart.tgs"]);
    let tgs_hero = tgs_stars.as_ref().or(tgs_gift.as_ref());

    // 1. Main Chat Showcase (Dark & Light)
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    let main_win = build_main_chat_window(tgs_hero);
    present_and_settle(&main_win, 180);
    capture_window_png(&main_win, &out_dir.join("01-main-chat-dark.png"))?;

    style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
    pump_events_ms(140);
    capture_window_png(&main_win, &out_dir.join("02-main-chat-light.png"))?;
    main_win.close();
    pump_events_ms(60);

    // Switch back to Dark for the remaining feature shots
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    pump_events_ms(60);

    // 2. M4 Bots, Inline Keyboards, Reply Keyboard & InlineResultsBar
    let bots_win = build_bots_showcase_window();
    present_and_settle(&bots_win, 180);
    capture_window_png(&bots_win, &out_dir.join("03-bots-keyboards-inline-dark.png"))?;
    bots_win.close();
    pump_events_ms(60);

    // 3. M4.4 Real WebKitGTK 6.0 Mini App Window
    #[cfg(feature = "webapps")]
    {
        let webapp_win = build_real_webapp_window();
        present_and_settle(&webapp_win, 900);
        capture_window_png(&webapp_win, &out_dir.join("04-mini-app-webkit6-dark.png"))?;
        webapp_win.close();
        pump_events_ms(80);
    }

    // 4. M2 Preferences Dialog (8 sections)
    let prefs_win = build_preferences_showcase_window();
    present_and_settle(&prefs_win, 160);
    capture_window_png(&prefs_win, &out_dir.join("05-preferences-dialog-dark.png"))?;
    prefs_win.close();
    pump_events_ms(60);

    // 5. M3.5 Chat Profile & Shared Media Tabs
    let profile_win = build_profile_showcase_window();
    present_and_settle(&profile_win, 160);
    capture_window_png(&profile_win, &out_dir.join("06-chat-profile-media-dark.png"))?;
    profile_win.close();
    pump_events_ms(60);

    // 6. M3.5 Multi-Select & Voice Recording Showcase
    let select_win = build_multiselect_voice_window();
    present_and_settle(&select_win, 160);
    capture_window_png(
        &select_win,
        &out_dir.join("07-multiselect-voice-recording-dark.png"),
    )?;
    select_win.close();
    pump_events_ms(60);

    // 7. Animation 1: Real tlottie TGS Stickers (30 FPS, 90 frames = 3.0s)
    record_tgs_animation(
        out_dir,
        &[
            ("Gift", "Gift.tgs", tgs_gift.as_ref()),
            ("Your Stars", "YourStars.tgs", tgs_stars.as_ref()),
            ("Stars Sent", "StarsSent.tgs", tgs_sent.as_ref()),
            ("Voice Start", "VoiceStart.tgs", tgs_voice.as_ref()),
        ],
    )?;

    // 8. Animation 2: Real GTK4 Interactive UI Tour (24 FPS, 120 frames = 5.0s)
    record_ui_tour_animation(out_dir, tgs_hero)?;

    Ok(())
}

fn load_tgs(candidates: &[&str]) -> Option<TgsAnimation> {
    let base = tgs_assets_dir();
    for rel in candidates {
        let p = base.join(rel);
        if p.exists() {
            match TgsAnimation::from_tgs_file(&p) {
                Ok(anim) => return Some(anim),
                Err(e) => eprintln!("showcase: failed to load {}: {e}", p.display()),
            }
        }
    }
    None
}

fn pump_events_ms(ms: u64) {
    let ctx = glib::MainContext::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < deadline {
        while ctx.iteration(false) {}
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    while ctx.iteration(false) {}
}

fn present_and_settle(win: &adw::Window, settle_ms: u64) {
    win.present();
    pump_events_ms(settle_ms);
}

fn capture_window_png(win: &adw::Window, path: &Path) -> anyhow::Result<()> {
    let widget = win.upcast_ref::<gtk::Widget>();
    for attempt in 0..10 {
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        let w = widget.width().max(1) as f64;
        let h = widget.height().max(1) as f64;
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w, h);
        if let Some(node) = snapshot.to_node() {
            let renderer = widget
                .native()
                .and_then(|n| n.renderer())
                .ok_or_else(|| anyhow::anyhow!("No GSK renderer attached for {}", path.display()))?;
            let bounds = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
            let texture = renderer.render_texture(&node, Some(&bounds));
            texture.save_to_png(path)?;
            if !path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("frame_"))
            {
                eprintln!(
                    "showcase: saved {} ({}x{})",
                    path.display(),
                    texture.width(),
                    texture.height()
                );
            }
            return Ok(());
        }
        widget.queue_draw();
        pump_events_ms(20 + attempt * 10);
    }
    anyhow::bail!("Empty GSK render node for {} after retries", path.display())
}

fn encode_frames_to_webm_and_gif(
    frames_dir: &Path,
    fps: u32,
    webm_path: &Path,
    gif_path: &Path,
) -> anyhow::Result<()> {
    let pattern = frames_dir.join("frame_%04d.png");
    let caps = format!("image/png,framerate={fps}/1");
    let status = Command::new("gst-launch-1.0")
        .args([
            "-q",
            "multifilesrc",
            &format!("location={}", pattern.display()),
            "index=0",
            &format!("caps={caps}"),
            "!",
            "pngdec",
            "!",
            "videoconvert",
            "!",
            "vp9enc",
            "deadline=1",
            "cpu-used=4",
            "target-bitrate=2800000",
            "!",
            "webmmux",
            "!",
            "filesink",
            &format!("location={}", webm_path.display()),
        ])
        .status()?;
    if !status.success() {
        anyhow::bail!("gst-launch-1.0 failed encoding {}", webm_path.display());
    }
    eprintln!("showcase: encoded {}", webm_path.display());

    // Also generate a crisp compact GIF (every 2nd frame for snappy size, or full at <=24fps)
    let mut gif_frames: Vec<PathBuf> = fs::read_dir(frames_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .collect();
    gif_frames.sort();

    let step = if fps >= 30 { 2 } else { 2 };
    let eff_fps = (fps / step as u32).max(1);
    let delay_cs = (100 / eff_fps).max(4);

    let mut cmd = Command::new("magick");
    cmd.args(["-delay", &delay_cs.to_string(), "-loop", "0"]);
    for frame in gif_frames.iter().step_by(step) {
        cmd.arg(frame);
    }
    cmd.args(["-resize", "820x>", "-layers", "Optimize", gif_path.to_str().unwrap()]);
    let gif_status = cmd.status()?;
    if !gif_status.success() {
        anyhow::bail!("magick failed encoding {}", gif_path.display());
    }
    eprintln!("showcase: encoded {}", gif_path.display());
    Ok(())
}

// =============================================================================
// Shared UI building blocks (styled with real telegram-adwaita & Libadwaita CSS)
// =============================================================================

fn make_gradient_texture(w: i32, h: i32, c1: (u8, u8, u8), c2: (u8, u8, u8), label: &str) -> gdk::MemoryTexture {
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let ty = y as f32 / (h.max(1) - 1).max(1) as f32;
        for x in 0..w {
            let tx = x as f32 / (w.max(1) - 1).max(1) as f32;
            let t = (tx * 0.55 + ty * 0.45).clamp(0.0, 1.0);
            let r = (c1.0 as f32 * (1.0 - t) + c2.0 as f32 * t) as u8;
            let g = (c1.1 as f32 * (1.0 - t) + c2.1 as f32 * t) as u8;
            let b = (c1.2 as f32 * (1.0 - t) + c2.2 as f32 * t) as u8;
            // Subtle decorative diagonal light wave
            let wave = ((tx * 6.0 + ty * 4.0).sin() * 14.0) as i16;
            let idx = ((y * w + x) * 4) as usize;
            data[idx] = (r as i16 + wave).clamp(0, 255) as u8;
            data[idx + 1] = (g as i16 + wave).clamp(0, 255) as u8;
            data[idx + 2] = (b as i16 + wave).clamp(0, 255) as u8;
            data[idx + 3] = 255;
        }
    }
    let _ = label;
    gdk::MemoryTexture::new(
        w,
        h,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(data),
        (w * 4) as usize,
    )
}

fn make_bubble(outgoing: bool, child: &impl IsA<gtk::Widget>) -> gtk::Box {
    let bubble = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(if outgoing {
            gtk::Align::End
        } else {
            gtk::Align::Start
        })
        .css_classes(if outgoing {
            vec!["showcase-bubble", "showcase-bubble-out"]
        } else {
            vec!["showcase-bubble", "showcase-bubble-in"]
        })
        .build();
    bubble.append(child);
    bubble
}

fn make_waveform_widget(samples: &[f64], progress: f64) -> gtk::DrawingArea {
    // Pack through our real 5-bit TDLib voice_recorder waveform packer and unpack!
    let packed = voice_recorder::pack_waveform(samples);
    let bars = unpack_5bit_bars(&packed, 36);
    let area = gtk::DrawingArea::builder()
        .content_width(180)
        .content_height(28)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |_, cr, width, height| {
        let n = bars.len().max(1);
        let step = width as f64 / n as f64;
        let bar_w = (step * 0.62).clamp(2.0, 4.0);
        for (i, &amp) in bars.iter().enumerate() {
            let x = i as f64 * step + (step - bar_w) * 0.5;
            let bar_h = (amp * (height as f64 - 4.0)).max(3.0);
            let y = (height as f64 - bar_h) * 0.5;
            let played = (i as f64 / n as f64) <= progress;
            if played {
                cr.set_source_rgba(0.21, 0.52, 0.89, 1.0);
            } else {
                cr.set_source_rgba(0.55, 0.60, 0.68, 0.45);
            }
            cr.rectangle(x, y, bar_w, bar_h);
            let _ = cr.fill();
        }
    });
    area
}

fn unpack_5bit_bars(packed: &[u8], count: usize) -> Vec<f64> {
    let total_bits = packed.len() * 8;
    let n_values = total_bits / 5;
    if n_values == 0 {
        return vec![0.35; count];
    }
    let mut vals = Vec::with_capacity(n_values);
    for i in 0..n_values {
        let bit = i * 5;
        let byte_idx = bit / 8;
        let bit_off = bit % 8;
        let mut v = (packed[byte_idx] >> bit_off) as u16;
        if bit_off > 3 && byte_idx + 1 < packed.len() {
            v |= (packed[byte_idx + 1] as u16) << (8 - bit_off);
        }
        vals.push(((v & 0x1f) as f64 / 31.0).max(0.12));
    }
    (0..count)
        .map(|i| vals[(i * vals.len()) / count])
        .collect()
}

fn make_sidebar_chat_row(
    title: &str,
    preview: &str,
    time: &str,
    unread: u32,
    pinned: bool,
    selected: bool,
    verified: bool,
) -> gtk::Box {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(8)
        .margin_end(8)
        .css_classes(if selected {
            vec!["showcase-chat-row", "showcase-chat-row-selected"]
        } else {
            vec!["showcase-chat-row"]
        })
        .build();

    let avatar = adw::Avatar::new(44, Some(title), true);
    row.append(&avatar);

    let text_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();

    let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let name_lbl = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    top.append(&name_lbl);
    if verified {
        let badge = gtk::Image::builder()
            .icon_name("tg-circle-check-filled-symbolic")
            .pixel_size(13)
            .css_classes(["accent"])
            .build();
        top.append(&badge);
    }
    let spacer = gtk::Box::builder().hexpand(true).build();
    top.append(&spacer);
    let time_lbl = gtk::Label::builder()
        .label(time)
        .css_classes(["dim-label", "caption"])
        .build();
    top.append(&time_lbl);

    let bot = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let prev_lbl = gtk::Label::builder()
        .label(preview)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["dim-label", "caption"])
        .build();
    bot.append(&prev_lbl);

    if unread > 0 {
        let pill = gtk::Label::builder()
            .label(&unread.to_string())
            .css_classes(["showcase-unread-pill"])
            .build();
        bot.append(&pill);
    } else if pinned {
        let pin = gtk::Image::builder()
            .icon_name("view-pin-symbolic")
            .pixel_size(12)
            .css_classes(["dim-label"])
            .build();
        bot.append(&pin);
    }

    text_col.append(&top);
    text_col.append(&bot);
    row.append(&text_col);
    row
}

fn make_sidebar() -> adw::ToolbarView {
    let view = adw::ToolbarView::new();

    let header = adw::HeaderBar::new();
    let menu_btn = gtk::Button::from_icon_name("open-menu-symbolic");
    let search_btn = gtk::ToggleButton::builder()
        .icon_name("system-search-symbolic")
        .build();
    header.pack_start(&menu_btn);
    header.set_title_widget(Some(&adw::WindowTitle::new("Telegram Adwaita", "Fedora 45 • TDLib 1.8.61")));
    header.pack_end(&search_btn);
    view.add_top_bar(&header);

    // Folders bar
    let folders = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .margin_start(8)
        .margin_end(8)
        .margin_top(4)
        .margin_bottom(6)
        .build();
    for (idx, (label, badge)) in [("All", "12"), ("Dev", "3"), ("Bots", "2"), ("Channels", "")].iter().enumerate() {
        let btn = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .css_classes(if idx == 0 {
                vec!["showcase-folder-tab", "showcase-folder-active"]
            } else {
                vec!["showcase-folder-tab"]
            })
            .build();
        btn.append(&gtk::Label::new(Some(label)));
        if !badge.is_empty() {
            btn.append(
                &gtk::Label::builder()
                    .label(*badge)
                    .css_classes(["caption", "dim-label"])
                    .build(),
            );
        }
        folders.append(&btn);
    }
    view.add_top_bar(&folders);

    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_start(6)
        .margin_end(6)
        .build();

    let chats = [
        ("GTK4 & Rust Linux", "Album (3 photos) • M4 Mini Apps live!", "01:12", 0, true, true, true),
        ("BotFather", "/mybots — Inline keyboards ready", "00:54", 2, true, false, true),
        ("Saved Messages", "Voice note (0:18) • 5-bit waveform", "00:41", 0, true, false, false),
        ("Unigram News", "TDLib Layer 222 • WebKitGTK 6.0", "23:55", 7, false, false, true),
        ("Alexey • Fedora", "tlottie renders TGS at 60 FPS!", "23:18", 1, false, false, false),
        ("Linux Desktop Group", "Poll: Next milestone M5 Stars?", "22:09", 0, false, false, false),
        ("GIF Inline Bot", "Inline results grid + pagination", "21:30", 0, false, false, true),
        ("PipeWire Audio", "Opus/OGG voice recording works!", "20:15", 0, false, false, false),
    ];
    for (title, prev, time, unread, pinned, sel, ver) in chats {
        list.append(&make_sidebar_chat_row(title, prev, time, unread, pinned, sel, ver));
    }

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .vexpand(true)
        .build();
    view.set_content(Some(&scrolled));
    view
}

// =============================================================================
// 1 & 2. Main Chat Showcase Window (Dark & Light)
// =============================================================================

fn build_main_chat_window(tgs_gift: Option<&TgsAnimation>) -> adw::Window {
    let win = adw::Window::builder()
        .title("Telegram Adwaita")
        .default_width(1260)
        .default_height(820)
        .build();

    let split = adw::NavigationSplitView::builder()
        .min_sidebar_width(300.0)
        .max_sidebar_width(340.0)
        .sidebar_width_fraction(0.28)
        .build();

    let sidebar_page = adw::NavigationPage::new(&make_sidebar(), "Chats");
    split.set_sidebar(Some(&sidebar_page));

    // Content pane
    let content_view = adw::ToolbarView::new();

    let header = adw::HeaderBar::new();
    let chat_title_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    chat_title_box.append(&adw::Avatar::new(32, Some("GTK4 & Rust Linux"), true));
    chat_title_box.append(&adw::WindowTitle::new(
        "GTK4 & Rust Linux",
        "4 218 members, 312 online • Forum",
    ));
    header.set_title_widget(Some(&chat_title_box));
    header.pack_end(&gtk::Button::from_icon_name("view-more-symbolic"));
    header.pack_end(&gtk::Button::from_icon_name("system-search-symbolic"));
    content_view.add_top_bar(&header);

    // Global MediaPlayerBar (M3.5)
    let player_bar = make_showcase_media_player_bar("Alexey • Voice Note", "0:09 / 0:18", "1.5×", 0.52);
    content_view.add_top_bar(&player_bar);

    // Pinned Message Bar (M3)
    let pinned_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["showcase-top-strip"])
        .build();
    let pin_accent = gtk::Box::builder()
        .width_request(3)
        .height_request(28)
        .css_classes(["showcase-pin-accent"])
        .build();
    pinned_bar.append(&pin_accent);
    let pin_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    pin_col.set_hexpand(true);
    pin_col.append(
        &gtk::Label::builder()
            .label("Pinned Message #3")
            .xalign(0.0)
            .css_classes(["accent", "caption-heading"])
            .build(),
    );
    pin_col.append(
        &gtk::Label::builder()
            .label("M0–M4 complete: 149/149 unit tests green • Pure-Rust TGS + WebKitGTK 6.0 Mini Apps")
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption"])
            .build(),
    );
    pinned_bar.append(&pin_col);
    pinned_bar.append(&gtk::Image::from_icon_name("view-pin-symbolic"));
    content_view.add_top_bar(&pinned_bar);

    // Forum Topics Bar (M3)
    let topics = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .css_classes(["showcase-topics-strip"])
        .build();
    for (idx, t) in ["# General", "# Releases", "# Bots & Mini Apps", "# Performance 120 FPS"].iter().enumerate() {
        topics.append(
            &gtk::Label::builder()
                .label(*t)
                .css_classes(if idx == 0 {
                    vec!["showcase-topic-pill", "showcase-topic-active"]
                } else {
                    vec!["showcase-topic-pill"]
                })
                .build(),
        );
    }
    content_view.add_top_bar(&topics);

    // Chat messages
    let msgs = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(16)
        .margin_end(16)
        .build();

    // Message 1: Media Album Collage (3-photo real album_layout) + Reactions
    {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.append(
            &gtk::Label::builder()
                .label("Alexey • Fedora")
                .xalign(0.0)
                .css_classes(["accent", "caption-heading"])
                .build(),
        );

        let grid = gtk::Grid::builder()
            .column_spacing(3)
            .row_spacing(3)
            .column_homogeneous(true)
            .build();
        let specs = [
            (0, 0, 4, 2, 224, 186, (38, 99, 235), (124, 58, 237), "Photo 1"),
            (4, 0, 2, 1, 112, 91, (16, 185, 129), (14, 116, 144), "Photo 2"),
            (4, 1, 2, 1, 112, 91, (234, 88, 12), (219, 39, 119), "Photo 3"),
        ];
        for (c, r, cs, rs, w, h, c1, c2, lbl) in specs {
            let pic = gtk::Picture::builder()
                .paintable(&make_gradient_texture(w, h, c1, c2, lbl))
                .content_fit(gtk::ContentFit::Cover)
                .width_request(w)
                .height_request(h)
                .css_classes(["showcase-album-tile"])
                .build();
            grid.attach(&pic, c, r, cs, rs);
        }
        body.append(&grid);

        body.append(
            &gtk::Label::builder()
                .label("Media album grouping (`media_album_id`) + responsive collage layout + async TextureCache!")
                .wrap(true)
                .max_width_chars(46)
                .xalign(0.0)
                .build(),
        );

        let reactions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for (idx, r) in [("🔥 14", true), ("👍 8", false), ("⚡ 5", false)].iter().enumerate() {
            let _ = idx;
            reactions.append(
                &gtk::Label::builder()
                    .label(r.0)
                    .css_classes(if r.1 {
                        vec!["showcase-reaction", "showcase-reaction-chosen"]
                    } else {
                        vec!["showcase-reaction"]
                    })
                    .build(),
            );
        }
        let time = gtk::Label::builder()
            .label("01:08")
            .hexpand(true)
            .xalign(1.0)
            .css_classes(["dim-label", "caption"])
            .build();
        reactions.append(&time);
        body.append(&reactions);

        msgs.append(&make_bubble(false, &body));
    }

    // Message 2: Outgoing Voice Note (real 5-bit waveform) + TGS Sticker side-by-side row
    {
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(16)
            .halign(gtk::Align::End)
            .build();

        // Real tlottie frame rendered directly from Gift.tgs!
        if let Some(anim) = tgs_gift {
            if let Ok(frame) = anim.render_frame_rgba((anim.frame_count() / 3) as f32, 108, 108) {
                let sticker_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
                let pic = gtk::Picture::builder()
                    .paintable(&frame.into_memory_texture())
                    .width_request(96)
                    .height_request(96)
                    .build();
                sticker_box.append(&pic);
                sticker_box.append(
                    &gtk::Label::builder()
                        .label("tlottie TGS • 60 FPS")
                        .css_classes(["caption", "dim-label"])
                        .build(),
                );
                row.append(&sticker_box);
            }
        }

        let voice_body = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let play_btn = gtk::Button::builder()
            .icon_name("media-playback-pause-symbolic")
            .css_classes(["circular", "suggested-action"])
            .valign(gtk::Align::Center)
            .build();
        voice_body.append(&play_btn);

        let wf_col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let samples = [
            0.15, 0.42, 0.85, 0.60, 0.30, 0.72, 0.95, 0.55, 0.40, 0.88, 0.65, 0.28, 0.50, 0.92,
            0.70, 0.35, 0.62, 0.48, 0.22, 0.78, 0.82, 0.45, 0.30, 0.68,
        ];
        wf_col.append(&make_waveform_widget(&samples, 0.52));
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        meta.append(
            &gtk::Label::builder()
                .label("0:09 / 0:18 • Opus/PipeWire")
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        meta.append(
            &gtk::Label::builder()
                .label("1.5×")
                .css_classes(["showcase-speed-pill"])
                .build(),
        );
        wf_col.append(&meta);
        voice_body.append(&wf_col);
        row.append(&make_bubble(true, &voice_body));

        msgs.append(&row);
    }

    // Message 3: Bot message with Inline Keyboard (M4.2) + Poll side-by-side
    {
        let bot_wrap = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .halign(gtk::Align::Start)
            .build();

        let bot_body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        bot_body.append(
            &gtk::Label::builder()
                .label("TelegramAdwaitaBot  BOT")
                .xalign(0.0)
                .css_classes(["accent", "caption-heading"])
                .build(),
        );
        bot_body.append(
            &gtk::Label::builder()
                .label("M4 Bots & Mini Apps ready! Pick an action below or type `@gif` inline:")
                .wrap(true)
                .max_width_chars(46)
                .xalign(0.0)
                .build(),
        );
        bot_wrap.append(&make_bubble(false, &bot_body));

        let kbd = make_inline_keyboard_widget(&[
            &[("🚀 Open Mini App ↗", true), ("📋 Copy Link", false)],
            &[("🔍 Try Inline @gif", false), ("✅ Callback OK", false)],
        ]);
        bot_wrap.append(&kbd);
        msgs.append(&bot_wrap);
    }

    let clamp = adw::Clamp::builder()
        .maximum_size(780)
        .child(&msgs)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .vexpand(true)
        .build();
    content_view.set_content(Some(&scrolled));

    // Bottom ChatActionBar
    let action_bar = make_showcase_action_bar("Message or /command...", false, false);
    let action_clamp = adw::Clamp::builder()
        .maximum_size(780)
        .child(&action_bar)
        .build();
    content_view.add_bottom_bar(&action_clamp);

    let content_page = adw::NavigationPage::new(&content_view, "Chat");
    split.set_content(Some(&content_page));

    win.set_content(Some(&split));
    win
}

fn make_showcase_media_player_bar(title: &str, time: &str, speed: &str, frac: f64) -> gtk::Box {
    let bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["showcase-player-bar"])
        .build();
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    row.append(
        &gtk::Button::builder()
            .icon_name("media-playback-pause-symbolic")
            .css_classes(["flat", "circular"])
            .build(),
    );
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["caption-heading"])
            .build(),
    );
    col.append(
        &gtk::Label::builder()
            .label(time)
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build(),
    );
    row.append(&col);
    row.append(
        &gtk::Button::builder()
            .label(speed)
            .css_classes(["flat", "showcase-speed-btn"])
            .build(),
    );
    row.append(
        &gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular"])
            .build(),
    );
    bar.append(&row);

    let prog = gtk::ProgressBar::builder()
        .fraction(frac)
        .css_classes(["osd"])
        .build();
    bar.append(&prog);
    bar
}

fn make_inline_keyboard_widget(rows: &[&[(&str, bool)]]) -> gtk::Box {
    let kbd = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .width_request(360)
        .build();
    for r in rows {
        let hbox = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .homogeneous(true)
            .build();
        for &(label, accent) in *r {
            let btn = gtk::Button::builder()
                .label(label)
                .css_classes(if accent {
                    vec!["showcase-inline-btn", "showcase-inline-btn-accent"]
                } else {
                    vec!["showcase-inline-btn"]
                })
                .build();
            hbox.append(&btn);
        }
        kbd.append(&hbox);
    }
    kbd
}

fn make_showcase_action_bar(text: &str, recording: bool, show_kbd_toggle: bool) -> gtk::Box {
    let bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(10)
        .css_classes(["showcase-action-bar"])
        .build();

    if recording {
        let dot = gtk::Box::builder()
            .width_request(10)
            .height_request(10)
            .valign(gtk::Align::Center)
            .css_classes(["showcase-rec-dot"])
            .build();
        bar.append(&dot);
        bar.append(
            &gtk::Label::builder()
                .label(text)
                .css_classes(["heading", "numeric"])
                .build(),
        );
        let live_wf = make_waveform_widget(
            &[0.2, 0.5, 0.9, 0.7, 0.4, 0.85, 0.95, 0.6, 0.3, 0.75, 0.55, 0.88],
            1.0,
        );
        bar.append(&live_wf);
        bar.append(
            &gtk::Button::builder()
                .label("Cancel")
                .css_classes(["flat", "destructive-action"])
                .build(),
        );
        bar.append(
            &gtk::Button::builder()
                .icon_name("go-up-symbolic")
                .css_classes(["circular", "suggested-action"])
                .build(),
        );
    } else {
        bar.append(
            &gtk::Button::builder()
                .label("/")
                .css_classes(["flat", "circular", "heading"])
                .build(),
        );
        bar.append(
            &gtk::Button::builder()
                .icon_name("mail-attachment-symbolic")
                .css_classes(["flat", "circular"])
                .build(),
        );
        let entry = gtk::Entry::builder()
            .text(text)
            .hexpand(true)
            .build();
        bar.append(&entry);
        if show_kbd_toggle {
            bar.append(
                &gtk::Button::builder()
                    .icon_name("input-keyboard-symbolic")
                    .css_classes(["flat", "circular", "accent"])
                    .build(),
            );
        }
        bar.append(
            &gtk::Button::builder()
                .icon_name("face-smile-symbolic")
                .css_classes(["flat", "circular"])
                .build(),
        );
        bar.append(
            &gtk::Button::builder()
                .icon_name("audio-input-microphone-symbolic")
                .css_classes(["circular", "suggested-action"])
                .build(),
        );
    }
    bar
}

// =============================================================================
// 3. M4 Bots, Inline Keyboards, Reply Keyboard & InlineResultsBar Showcase
// =============================================================================

fn build_bots_showcase_window() -> adw::Window {
    let win = adw::Window::builder()
        .title("M4 — Bots, Keyboards & Inline Results")
        .default_width(980)
        .default_height(820)
        .build();

    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    title_box.append(&adw::Avatar::new(32, Some("BotFather"), true));
    title_box.append(&adw::WindowTitle::new(
        "BotFather",
        "bot • Inline & Reply Keyboards • Commands • @gif Inline",
    ));
    header.set_title_widget(Some(&title_box));
    tv.add_top_bar(&header);

    let main_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(14)
        .margin_bottom(10)
        .build();

    // Bot message + rich InlineKeyboard (with spinner button!)
    let bot_wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(5)
        .halign(gtk::Align::Start)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.append(
        &gtk::Label::builder()
            .label("BotFather  BOT")
            .xalign(0.0)
            .css_classes(["accent", "caption-heading"])
            .build(),
    );
    body.append(
        &gtk::Label::builder()
            .use_markup(true)
            .label("Choose a bot to manage or test <b>InlineKeyboardButtonType</b> handlers:\n• <a href=\"tg://bot_command?cmd=/mybots\">/mybots</a> — manage your bots\n• <a href=\"tg://bot_command?cmd=/newapp\">/newapp</a> — create a Mini App\n• <a href=\"https://t.me/BotFather\">t.me/BotFather</a> — routed via <b>getInternalLinkType</b>")
            .wrap(true)
            .max_width_chars(56)
            .xalign(0.0)
            .build(),
    );
    bot_wrap.append(&make_bubble(false, &body));

    // Inline keyboard with spinner on first button + icons
    let kbd = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .width_request(440)
        .build();
    let r1 = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .homogeneous(true)
        .build();
    let spin_btn = gtk::Button::builder()
        .css_classes(["showcase-inline-btn", "showcase-inline-btn-accent"])
        .build();
    let spin_content = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    spin_content.append(&adw::Spinner::new());
    spin_content.append(&gtk::Label::new(Some("Loading callback…")));
    spin_btn.set_child(Some(&spin_content));
    r1.append(&spin_btn);
    r1.append(
        &gtk::Button::builder()
            .label("🌐 Open Mini App ↗")
            .css_classes(["showcase-inline-btn", "showcase-inline-btn-accent"])
            .build(),
    );
    kbd.append(&r1);

    let r2 = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .homogeneous(true)
        .build();
    for lbl in ["🔐 Callback (2FA)", "📋 Copy Token", "↪ Switch Inline"] {
        r2.append(
            &gtk::Button::builder()
                .label(lbl)
                .css_classes(["showcase-inline-btn"])
                .build(),
        );
    }
    kbd.append(&r2);
    bot_wrap.append(&kbd);
    main_col.append(&bot_wrap);

    // InlineResultsBar panel above composer!
    let inline_panel = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["showcase-inline-panel"])
        .build();
    let inline_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    inline_hdr.append(
        &gtk::Label::builder()
            .label("Inline Results • @gif linux adwaita")
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["caption-heading", "accent"])
            .build(),
    );
    inline_hdr.append(
        &gtk::Button::builder()
            .label("Configure @gif in PM ↗")
            .css_classes(["flat", "caption"])
            .build(),
    );
    inline_panel.append(&inline_hdr);

    let grid = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .homogeneous(true)
        .build();
    for (c1, c2, tag) in [
        ((37, 99, 235), (6, 182, 212), "GIF 1"),
        ((139, 92, 246), (236, 72, 153), "GIF 2"),
        ((16, 185, 129), (59, 130, 246), "GIF 3"),
        ((245, 158, 11), (239, 68, 68), "GIF 4"),
        ((99, 102, 241), (168, 85, 247), "GIF 5"),
    ] {
        let tile = gtk::Overlay::new();
        tile.set_child(Some(
            &gtk::Picture::builder()
                .paintable(&make_gradient_texture(140, 88, c1, c2, tag))
                .content_fit(gtk::ContentFit::Cover)
                .height_request(88)
                .css_classes(["showcase-album-tile"])
                .build(),
        ));
        tile.add_overlay(
            &gtk::Label::builder()
                .label(tag)
                .halign(gtk::Align::End)
                .valign(gtk::Align::End)
                .margin_end(6)
                .margin_bottom(4)
                .css_classes(["showcase-gif-badge"])
                .build(),
        );
        grid.append(&tile);
    }
    inline_panel.append(&grid);
    main_col.append(&inline_panel);

    let clamp = adw::Clamp::builder()
        .maximum_size(860)
        .child(&main_col)
        .build();
    tv.set_content(Some(&clamp));

    // Bottom: ChatActionBar + ReplyKeyboard panel!
    let bottom_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    bottom_box.append(&make_showcase_action_bar("@gif linux adwaita", false, true));

    let reply_kbd = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .css_classes(["showcase-reply-kbd"])
        .build();
    for row_btns in [
        vec!["🚀 Launch Mini App", "📊 Create Poll"],
        vec!["👤 Share Users (ChooseChatsDialog)", "💬 Share Chat"],
        vec!["📞 Share Phone Number", "📍 Share Location"],
    ] {
        let h = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .homogeneous(true)
            .build();
        for lbl in row_btns {
            h.append(
                &gtk::Button::builder()
                    .label(lbl)
                    .css_classes(["showcase-reply-btn"])
                    .build(),
            );
        }
        reply_kbd.append(&h);
    }
    bottom_box.append(&reply_kbd);

    let bot_clamp = adw::Clamp::builder()
        .maximum_size(860)
        .child(&bottom_box)
        .build();
    tv.add_bottom_bar(&bot_clamp);

    win.set_content(Some(&tv));
    win
}

// =============================================================================
// 4. M4.4 REAL WebKitGTK 6.0 Mini App Window
// =============================================================================

#[cfg(feature = "webapps")]
fn build_real_webapp_window() -> adw::Window {
    use webkit6::prelude::*;

    let palette = ThemePalette::dark();
    let win = adw::Window::builder()
        .title("Telegram Mini App • WebKitGTK 6.0")
        .default_width(450)
        .default_height(720)
        .build();

    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let back_btn = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text("BackButton (web_app_setup_back_button)")
        .build();
    header.pack_start(&back_btn);
    header.set_title_widget(Some(&adw::WindowTitle::new(
        "TelegramAdwaita Mini App",
        "WebKitGTK 6.0 • TelegramWebviewProxy",
    )));
    header.pack_end(&gtk::Button::from_icon_name("view-more-symbolic"));
    tv.add_top_bar(&header);

    // Real WebKitGTK 6.0 UserContentManager + injected TelegramWebviewProxy!
    let ucm = webkit6::UserContentManager::new();
    let proxy_script = webkit6::UserScript::new(
        r#"
        window.TelegramWebviewProxy = {
            postEvent: function(eventType, eventData) {
                if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.telegramWebview) {
                    window.webkit.messageHandlers.telegramWebview.postMessage(
                        JSON.stringify({ eventType: eventType, eventData: eventData })
                    );
                }
            }
        };
        "#,
        webkit6::UserContentInjectedFrames::AllFrames,
        webkit6::UserScriptInjectionTime::Start,
        &[],
        &[],
    );
    ucm.add_script(&proxy_script);

    let main_btn = gtk::Button::builder()
        .label("Continue • MainButton")
        .hexpand(true)
        .css_classes(["suggested-action", "pill"])
        .build();
    let sec_btn = gtk::Button::builder()
        .label("Secondary")
        .css_classes(["pill"])
        .build();

    let bridge_log = Rc::new(RefCell::new(Vec::<String>::new()));
    let bridge_log_cb = bridge_log.clone();
    ucm.connect_script_message_received(Some("telegramWebview"), move |_, val| {
        let raw = val.to_str();
        if let Some(msg) = web_app_bridge::parse_bridge_message(&raw) {
            bridge_log_cb.borrow_mut().push(msg.event_type);
        }
    });
    let _ = ucm.register_script_message_handler("telegramWebview", None);

    let webview = webkit6::WebView::builder()
        .user_content_manager(&ucm)
        .vexpand(true)
        .hexpand(true)
        .build();

    let bg = palette.bg.hex();
    let sec_bg = palette.secondary_bg.hex();
    let text = palette.text.hex();
    let hint = palette.hint.hex();
    let accent = palette.accent_text.hex();
    let btn_hex = palette.button.hex();

    let html = format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
  body {{
    margin: 0; padding: 20px;
    background: {bg}; color: {text};
    font-family: Cantarell, system-ui, sans-serif;
  }}
  .hero {{
    background: linear-gradient(135deg, #2563eb, #7c3aed);
    border-radius: 16px; padding: 20px; margin-bottom: 16px;
    box-shadow: 0 8px 24px rgba(0,0,0,0.35);
  }}
  .hero h1 {{ margin: 0 0 6px 0; font-size: 20px; color: #fff; }}
  .hero p {{ margin: 0; font-size: 13px; color: rgba(255,255,255,0.88); }}
  .card {{
    background: {sec_bg}; border-radius: 14px; padding: 14px 16px;
    margin-bottom: 12px; border: 1px solid rgba(255,255,255,0.08);
  }}
  .card h2 {{ margin: 0 0 8px 0; font-size: 13px; color: {accent}; text-transform: uppercase; letter-spacing: 0.04em; }}
  .row {{ display: flex; justify-content: space-between; padding: 6px 0; font-size: 13px; border-bottom: 1px solid rgba(255,255,255,0.06); }}
  .row:last-child {{ border-bottom: none; }}
  .ok {{ color: #4ade80; font-weight: 600; }}
  .hint {{ color: {hint}; font-size: 12px; }}
  .pill {{ display: inline-block; background: {btn_hex}; color: #fff; padding: 3px 10px; border-radius: 999px; font-size: 11px; font-weight: 600; }}
</style>
</head>
<body>
  <div class="hero">
    <span class="pill">LIVE WEBKITGTK 6.0</span>
    <h1>Telegram Mini App Host</h1>
    <p>Running natively inside AdwWindow with TelegramWebviewProxy JS Bridge</p>
  </div>
  <div class="card">
    <h2>JS Bridge Handshake</h2>
    <div class="row"><span>window.TelegramWebviewProxy</span><span class="ok" id="proxy">Checking…</span></div>
    <div class="row"><span>Adwaita Theme Sync</span><span class="ok">{bg} / {accent}</span></div>
    <div class="row"><span>Device &amp; Secure Storage</span><span class="ok">Isolated JSON (0600)</span></div>
    <div class="row"><span>Main / Secondary / Back</span><span class="ok">Active</span></div>
  </div>
  <div class="card">
    <h2>Supported Bridge Events</h2>
    <div class="hint">
      web_app_ready • request_theme • request_viewport • setup_main_button •
      setup_secondary_button • setup_back_button • open_tg_link • open_popup •
      data_send • invoke_custom_method • device_storage_* • secure_storage_*
    </div>
  </div>
  <script>
    if (window.TelegramWebviewProxy) {{
      document.getElementById('proxy').textContent = 'Connected ✓';
      window.TelegramWebviewProxy.postEvent('web_app_ready', '{{}}');
      window.TelegramWebviewProxy.postEvent('web_app_request_theme', '{{}}');
    }}
  </script>
</body>
</html>"#
    );
    webview.load_html(&html, Some("https://telegram-adwaita.local/"));
    tv.set_content(Some(&webview));

    let footer = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .margin_start(14)
        .margin_end(14)
        .margin_top(10)
        .margin_bottom(12)
        .build();
    footer.append(&sec_btn);
    footer.append(&main_btn);
    tv.add_bottom_bar(&footer);

    win.set_content(Some(&tv));
    win
}

// =============================================================================
// 5. M2 Multi-Section Preferences Showcase
// =============================================================================

fn build_preferences_showcase_window() -> adw::Window {
    let win = adw::Window::builder()
        .title("Preferences — Telegram Adwaita")
        .default_width(920)
        .default_height(680)
        .build();

    let split = adw::NavigationSplitView::builder()
        .min_sidebar_width(240.0)
        .max_sidebar_width(270.0)
        .build();

    let nav_tv = adw::ToolbarView::new();
    let nav_hdr = adw::HeaderBar::new();
    nav_hdr.set_title_widget(Some(&adw::WindowTitle::new("Settings", "8 sections")));
    nav_tv.add_top_bar(&nav_hdr);

    let nav_list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .build();
    let sections = [
        ("avatar-default-symbolic", "My Account &amp; Profile", false),
        ("preferences-system-notifications-symbolic", "Notifications &amp; Sounds", false),
        ("security-high-symbolic", "Privacy &amp; Security", false),
        ("computer-symbolic", "Devices &amp; 2FA", false),
        ("drive-harddisk-symbolic", "Data &amp; Storage", false),
        ("network-server-symbolic", "Proxy (SOCKS5 / MTProto)", false),
        ("folder-symbolic", "Chat Folders", false),
        ("applications-graphics-symbolic", "Appearance &amp; Behavior", true),
    ];
    for (icon, title, active) in sections {
        let row = adw::ActionRow::builder().title(title).build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        nav_list.append(&row);
        if active {
            nav_list.select_row(Some(&row));
        }
    }
    nav_tv.set_content(Some(&nav_list));
    split.set_sidebar(Some(&adw::NavigationPage::new(&nav_tv, "Settings")));

    let page_tv = adw::ToolbarView::new();
    let page_hdr = adw::HeaderBar::new();
    page_hdr.set_title_widget(Some(&adw::WindowTitle::new(
        "Appearance & Behavior",
        "Synced with GSettings & TDLib",
    )));
    page_tv.add_top_bar(&page_hdr);

    let pref_page = adw::PreferencesPage::new();

    let g1 = adw::PreferencesGroup::builder()
        .title("Theme &amp; Typography")
        .build();
    let scheme_row = adw::ComboRow::builder()
        .title("Color Scheme")
        .subtitle("Follows Libadwaita StyleManager")
        .model(&gtk::StringList::new(&["System", "Light", "Dark"]))
        .selected(2)
        .build();
    g1.add(&scheme_row);
    let scale_row = adw::ActionRow::builder()
        .title("Message Font Scale")
        .subtitle("100% (75% – 160%)")
        .build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 75.0, 160.0, 5.0);
    scale.set_value(100.0);
    scale.set_width_request(170);
    scale.set_valign(gtk::Align::Center);
    scale_row.add_suffix(&scale);
    g1.add(&scale_row);
    let time_row = adw::ComboRow::builder()
        .title("Time Format")
        .model(&gtk::StringList::new(&["System", "24-hour (23:55)", "12-hour (11:55 PM)"]))
        .selected(1)
        .build();
    g1.add(&time_row);
    pref_page.add(&g1);

    let g2 = adw::PreferencesGroup::builder()
        .title("Animations &amp; Input")
        .build();
    let anim_row = adw::SwitchRow::builder()
        .title("Autoplay Animated Stickers &amp; GIFs")
        .subtitle("Pure-Rust tlottie with automatic unmap pause")
        .active(true)
        .build();
    g2.add(&anim_row);
    let send_row = adw::SwitchRow::builder()
        .title("Send with Ctrl+Enter")
        .subtitle("Enter inserts a newline")
        .active(false)
        .build();
    g2.add(&send_row);
    pref_page.add(&g2);

    let g3 = adw::PreferencesGroup::builder()
        .title("Storage &amp; Network Summary")
        .build();
    let cache_row = adw::ActionRow::builder()
        .title("TDLib Cache &amp; File Verifier")
        .subtitle("142.8 MB across 6 categories • Background verifier active")
        .build();
    cache_row.add_suffix(
        &gtk::Button::builder()
            .label("Optimize")
            .valign(gtk::Align::Center)
            .build(),
    );
    g3.add(&cache_row);
    let proxy_row = adw::ActionRow::builder()
        .title("Active Proxy")
        .subtitle("SOCKS5 / HTTP / MTProto with live latency ping")
        .build();
    proxy_row.add_suffix(
        &gtk::Label::builder()
            .label("28 ms")
            .css_classes(["success", "caption-heading"])
            .build(),
    );
    g3.add(&proxy_row);
    pref_page.add(&g3);

    page_tv.set_content(Some(&pref_page));
    split.set_content(Some(&adw::NavigationPage::new(&page_tv, "Appearance")));

    win.set_content(Some(&split));
    win
}

// =============================================================================
// 6. M3.5 ChatInfoWindow Profile & Shared Media Showcase
// =============================================================================

fn build_profile_showcase_window() -> adw::Window {
    let win = adw::Window::builder()
        .title("Chat Info — GTK4 & Rust Linux")
        .default_width(540)
        .default_height(780)
        .build();

    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Group Info", "")));
    tv.add_top_bar(&header);

    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    // Hero
    let hero = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    hero.append(&adw::Avatar::new(92, Some("GTK4 & Rust Linux"), true));
    let name_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    name_row.append(
        &gtk::Label::builder()
            .label("GTK4 & Rust Linux")
            .css_classes(["title-2"])
            .build(),
    );
    name_row.append(
        &gtk::Label::builder()
            .label("VERIFIED")
            .css_classes(["showcase-badge-pill"])
            .build(),
    );
    hero.append(&name_row);
    hero.append(
        &gtk::Label::builder()
            .label("4 218 members • 312 online")
            .css_classes(["dim-label"])
            .build(),
    );
    col.append(&hero);

    // Action pills
    let actions = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .build();
    for (icon, lbl, destr) in [
        ("notifications-disabled-symbolic", "Mute", false),
        ("edit-copy-symbolic", "Copy Link", false),
        ("system-search-symbolic", "Search", false),
        ("application-exit-symbolic", "Leave", true),
    ] {
        let btn = gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name(icon)
                    .label(lbl)
                    .build(),
            )
            .css_classes(if destr {
                vec!["pill", "destructive-action"]
            } else {
                vec!["pill"]
            })
            .build();
        actions.append(&btn);
    }
    col.append(&actions);

    // Info group
    let info = adw::PreferencesGroup::new();
    info.add(
        &adw::ActionRow::builder()
            .title("Description")
            .subtitle("Native Linux Telegram client in Rust + GTK 4.16 / Libadwaita 1.8 + TDLib 1.8.61")
            .build(),
    );
    info.add(
        &adw::ActionRow::builder()
            .title("Username")
            .subtitle("https://t.me/telegram_adwaita")
            .build(),
    );
    col.append(&info);

    // ViewSwitcher + 3-column Shared Media grid
    let stack = adw::ViewStack::new();
    let media_grid = gtk::Grid::builder()
        .column_spacing(4)
        .row_spacing(4)
        .column_homogeneous(true)
        .margin_top(6)
        .build();
    let palette_pairs = [
        ((37, 99, 235), (14, 165, 233)),
        ((124, 58, 237), (236, 72, 153)),
        ((16, 185, 129), (20, 184, 166)),
        ((245, 158, 11), (234, 88, 12)),
        ((99, 102, 241), (59, 130, 246)),
        ((219, 39, 119), (147, 51, 234)),
    ];
    for (i, (c1, c2)) in palette_pairs.iter().enumerate() {
        let pic = gtk::Picture::builder()
            .paintable(&make_gradient_texture(160, 110, *c1, *c2, ""))
            .content_fit(gtk::ContentFit::Cover)
            .height_request(104)
            .css_classes(["showcase-album-tile"])
            .build();
        media_grid.attach(&pic, (i % 3) as i32, (i / 3) as i32, 1, 1);
    }
    stack.add_titled_with_icon(&media_grid, Some("media"), "Media", "image-x-generic-symbolic");
    stack.add_titled_with_icon(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("members"), "Members", "system-users-symbolic");
    stack.add_titled_with_icon(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("files"), "Files", "folder-documents-symbolic");
    stack.add_titled_with_icon(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("links"), "Links", "insert-link-symbolic");
    stack.add_titled_with_icon(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("voice"), "Voice", "audio-input-microphone-symbolic");

    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    col.append(&switcher);
    col.append(&stack);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&col)
        .vexpand(true)
        .build();
    tv.set_content(Some(&scrolled));
    win.set_content(Some(&tv));
    win
}

// =============================================================================
// 7. M3.5 Multi-Select & Voice Recording Showcase
// =============================================================================

fn build_multiselect_voice_window() -> adw::Window {
    let win = adw::Window::builder()
        .title("M3.5 — Multi-Select Bulk Actions & Voice Recording")
        .default_width(920)
        .default_height(740)
        .build();

    let tv = adw::ToolbarView::new();
    let hdr = adw::HeaderBar::new();
    hdr.set_title_widget(Some(&adw::WindowTitle::new(
        "Saved Messages",
        "Multi-Select Mode (3 selected) + PipeWire/Opus Voice Recorder",
    )));
    tv.add_top_bar(&hdr);

    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(14)
        .margin_bottom(14)
        .margin_start(18)
        .margin_end(18)
        .build();

    let items = [
        (false, true, "Fixed SIGSEGV in ChatHistoryModel::append by emitting atomic items_changed per step"),
        (true, true, "Added graceful TDLib shutdown (send_close + drain AuthorizationState::Closed)"),
        (false, false, "Message not selected — click or Ctrl+Click any row to toggle selection"),
        (true, true, "ForwardDialog::new_multiple forwards all selected messages sorted chronologically"),
    ];
    for (out, selected, text) in items {
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .css_classes(if selected {
                vec!["chat-history-item-container", "selected-message"]
            } else {
                vec!["chat-history-item-container"]
            })
            .build();
        let cb = gtk::CheckButton::builder()
            .active(selected)
            .valign(gtk::Align::Center)
            .css_classes(["selection-mode"])
            .build();
        row.append(&cb);

        let lbl = gtk::Label::builder()
            .label(text)
            .wrap(true)
            .max_width_chars(56)
            .xalign(0.0)
            .build();
        let bubble = make_bubble(out, &lbl);
        bubble.set_hexpand(true);
        row.append(&bubble);
        list.append(&row);
    }

    // Also include a live Voice Recording card preview
    let rec_card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(14)
        .css_classes(["showcase-inline-panel"])
        .build();
    rec_card.append(
        &gtk::Label::builder()
            .label("Voice Recorder (PipeWire / GStreamer Opus+OGG + 5-bit Waveform)")
            .xalign(0.0)
            .css_classes(["caption-heading", "accent"])
            .build(),
    );
    rec_card.append(&make_showcase_action_bar("0:07", true, false));
    list.append(&rec_card);

    let clamp = adw::Clamp::builder().maximum_size(800).child(&list).build();
    tv.set_content(Some(&clamp));

    // Bottom Bulk Selection Action Bar (matching chat_history.ui!)
    let sel_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["selection-action-bar"])
        .build();
    sel_bar.append(
        &gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular"])
            .build(),
    );
    sel_bar.append(
        &gtk::Label::builder()
            .label("3 selected")
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["heading"])
            .build(),
    );
    sel_bar.append(
        &gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("edit-copy-symbolic")
                    .label("Copy")
                    .build(),
            )
            .css_classes(["flat"])
            .build(),
    );
    sel_bar.append(
        &gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("mail-forward-symbolic")
                    .label("Forward")
                    .build(),
            )
            .css_classes(["suggested-action"])
            .build(),
    );
    sel_bar.append(
        &gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("user-trash-symbolic")
                    .label("Delete")
                    .build(),
            )
            .css_classes(["destructive-action", "flat"])
            .build(),
    );
    let bot_clamp = adw::Clamp::builder().maximum_size(800).child(&sel_bar).build();
    tv.add_bottom_bar(&bot_clamp);

    win.set_content(Some(&tv));
    win
}

// =============================================================================
// 8. Animation 1: Real tlottie TGS Stickers (30 FPS, 90 frames = 3s)
// =============================================================================

fn record_tgs_animation(
    out_dir: &Path,
    anims: &[(&str, &str, Option<&TgsAnimation>)],
) -> anyhow::Result<()> {
    let available: Vec<(&str, &str, &TgsAnimation)> = anims
        .iter()
        .filter_map(|&(title, file, opt)| opt.map(|a| (title, file, a)))
        .collect();
    if available.is_empty() {
        eprintln!("showcase: no .tgs fixtures found, skipping anim-01");
        return Ok(());
    }

    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);

    let win = adw::Window::builder()
        .title("Pure-Rust TGS Lottie Renderer (tlottie)")
        .default_width(780)
        .default_height(380)
        .build();

    let tv = adw::ToolbarView::new();
    let hdr = adw::HeaderBar::new();
    hdr.set_title_widget(Some(&adw::WindowTitle::new(
        "Pure-Rust Animated TGS Stickers",
        "tlottie + flate2 • Background worker threads • Unmap pause",
    )));
    tv.add_top_bar(&hdr);

    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(16)
        .homogeneous(true)
        .margin_start(20)
        .margin_end(20)
        .margin_top(20)
        .margin_bottom(20)
        .valign(gtk::Align::Center)
        .build();

    let mut pics = Vec::new();
    for &(title, file, _) in &available {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .halign(gtk::Align::Center)
            .css_classes(["showcase-sticker-card"])
            .build();
        let pic = gtk::Picture::builder()
            .width_request(148)
            .height_request(148)
            .build();
        card.append(&pic);
        card.append(
            &gtk::Label::builder()
                .label(title)
                .css_classes(["heading"])
                .build(),
        );
        card.append(
            &gtk::Label::builder()
                .label(file)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        row.append(&card);
        pics.push(pic);
    }

    let frame_lbl = gtk::Label::builder()
        .label("Frame 00 / 90 • 30 FPS")
        .margin_bottom(10)
        .css_classes(["caption", "dim-label", "numeric"])
        .build();

    let root_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.set_vexpand(true);
    root_box.append(&row);
    root_box.append(&frame_lbl);
    tv.set_content(Some(&root_box));
    win.set_content(Some(&tv));

    present_and_settle(&win, 140);

    let frames_dir = out_dir.join(".tmp-anim-tgs");
    let _ = fs::remove_dir_all(&frames_dir);
    fs::create_dir_all(&frames_dir)?;

    let fps = 30u32;
    let total_frames = 90u32;
    for f in 0..total_frames {
        let t_sec = f as f64 / fps as f64;
        for (i, &(_, _, anim)) in available.iter().enumerate() {
            let fc = anim.frame_count().max(1);
            let idx = ((t_sec * anim.frame_rate() as f64) as u32) % fc;
            if let Ok(pixels) = anim.render_frame_rgba(idx as f32, 160, 160) {
                pics[i].set_paintable(Some(&pixels.into_memory_texture()));
            }
        }
        frame_lbl.set_label(&format!(
            "tlottie live rasterization • Frame {:02} / {} • 30 FPS",
            f + 1,
            total_frames
        ));
        pump_events_ms(12);
        capture_window_png(&win, &frames_dir.join(format!("frame_{f:04}.png")))?;
    }

    win.close();
    pump_events_ms(60);

    encode_frames_to_webm_and_gif(
        &frames_dir,
        fps,
        &out_dir.join("anim-01-tgs-stickers-tlottie.webm"),
        &out_dir.join("anim-01-tgs-stickers-tlottie.gif"),
    )?;
    let _ = fs::remove_dir_all(&frames_dir);
    Ok(())
}

// =============================================================================
// 9. Animation 2: Interactive GTK4 UI Tour (24 FPS, 120 frames = 5.0s)
// =============================================================================

fn record_ui_tour_animation(out_dir: &Path, tgs_gift: Option<&TgsAnimation>) -> anyhow::Result<()> {
    let style_manager = adw::StyleManager::default();
    style_manager.set_color_scheme(adw::ColorScheme::ForceDark);

    let win = adw::Window::builder()
        .title("Telegram Adwaita — M3.5 & M4 Interactive Tour")
        .default_width(1080)
        .default_height(720)
        .build();

    let tv = adw::ToolbarView::new();
    let hdr = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("GTK4 & Rust Linux", "Stage 1: Global MediaPlayerBar & TGS");
    hdr.set_title_widget(Some(&title));
    tv.add_top_bar(&hdr);

    // Animated MediaPlayerBar in a Revealer!
    let player_rev = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .reveal_child(false)
        .build();
    let player_prog = gtk::ProgressBar::builder().css_classes(["osd"]).build();
    let player_speed_btn = gtk::Button::builder()
        .label("1×")
        .css_classes(["flat", "showcase-speed-btn"])
        .build();
    let player_time = gtk::Label::builder()
        .label("0:01 / 0:18")
        .xalign(0.0)
        .css_classes(["caption", "dim-label", "numeric"])
        .build();
    {
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["showcase-player-bar"])
            .build();
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_start(14)
            .margin_end(14)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        row.append(
            &gtk::Button::builder()
                .icon_name("media-playback-pause-symbolic")
                .css_classes(["flat", "circular"])
                .build(),
        );
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_hexpand(true);
        col.append(
            &gtk::Label::builder()
                .label("Alexey • Voice Note (MediaPlaybackService)")
                .xalign(0.0)
                .css_classes(["caption-heading"])
                .build(),
        );
        col.append(&player_time);
        row.append(&col);
        row.append(&player_speed_btn);
        bar.append(&row);
        bar.append(&player_prog);
        player_rev.set_child(Some(&bar));
    }
    tv.add_top_bar(&player_rev);

    // Center chat content with live animated TGS sticker + bot keyboard
    let center = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(14)
        .margin_bottom(12)
        .build();

    let sticker_row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let tgs_pic = gtk::Picture::builder()
        .width_request(112)
        .height_request(112)
        .build();
    sticker_row.append(&tgs_pic);
    let info_lbl = gtk::Label::builder()
        .label("M3.5 + M4 live features:\n• Pure-Rust TGS Lottie stickers\n• Global MediaPlayerBar (1× / 1.5× / 2×)\n• Inline bots (@gif), Reply & Inline Keyboards\n• PipeWire Opus voice recording\n• Instant Dark ↔ Light Adwaita")
        .xalign(0.0)
        .wrap(true)
        .build();
    sticker_row.append(&make_bubble(false, &info_lbl));
    center.append(&sticker_row);

    let bot_kbd = make_inline_keyboard_widget(&[
        &[("🚀 Launch WebKit6 Mini App ↗", true), ("📋 Copy Deep Link", false)],
        &[("🔍 Switch Inline @gif", false), ("🔐 2FA Callback", false)],
    ]);
    center.append(&bot_kbd);

    // Animated InlineResultsBar Revealer!
    let inline_rev = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .reveal_child(false)
        .build();
    let inline_panel = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["showcase-inline-panel"])
        .build();
    inline_panel.append(
        &gtk::Label::builder()
            .label("InlineResultsBar • @gif fedora linux")
            .xalign(0.0)
            .css_classes(["caption-heading", "accent"])
            .build(),
    );
    let gif_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .homogeneous(true)
        .build();
    for (c1, c2) in [
        ((37, 99, 235), (6, 182, 212)),
        ((139, 92, 246), (236, 72, 153)),
        ((16, 185, 129), (59, 130, 246)),
        ((245, 158, 11), (239, 68, 68)),
    ] {
        gif_row.append(
            &gtk::Picture::builder()
                .paintable(&make_gradient_texture(140, 74, c1, c2, ""))
                .content_fit(gtk::ContentFit::Cover)
                .height_request(74)
                .css_classes(["showcase-album-tile"])
                .build(),
        );
    }
    inline_panel.append(&gif_row);
    inline_rev.set_child(Some(&inline_panel));
    center.append(&inline_rev);

    let clamp = adw::Clamp::builder().maximum_size(860).child(&center).build();
    tv.set_content(Some(&clamp));

    // Bottom: switching between composer entry & voice recorder + ReplyKeyboard revealer!
    let bottom_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let action_stack = gtk::Stack::new();
    let entry_widget = gtk::Entry::builder()
        .placeholder_text("Message or @bot query...")
        .hexpand(true)
        .build();
    let compose_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(8)
        .build();
    compose_bar.append(&gtk::Button::builder().label("/").css_classes(["flat", "circular", "heading"]).build());
    compose_bar.append(&entry_widget);
    compose_bar.append(&gtk::Button::builder().icon_name("audio-input-microphone-symbolic").css_classes(["circular", "suggested-action"]).build());
    action_stack.add_named(&compose_bar, Some("compose"));

    let rec_dot = gtk::Box::builder()
        .width_request(10)
        .height_request(10)
        .valign(gtk::Align::Center)
        .css_classes(["showcase-rec-dot"])
        .build();
    let rec_timer = gtk::Label::builder()
        .label("0:01")
        .css_classes(["heading", "numeric"])
        .build();
    let rec_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .margin_start(14)
        .margin_end(14)
        .margin_top(6)
        .margin_bottom(8)
        .build();
    rec_bar.append(&rec_dot);
    rec_bar.append(&rec_timer);
    rec_bar.append(&make_waveform_widget(&[0.3, 0.7, 0.9, 0.5, 0.8, 0.6, 0.95, 0.4, 0.75, 0.6], 1.0));
    rec_bar.append(&gtk::Button::builder().label("Cancel").css_classes(["flat", "destructive-action"]).build());
    rec_bar.append(&gtk::Button::builder().icon_name("go-up-symbolic").css_classes(["circular", "suggested-action"]).build());
    action_stack.add_named(&rec_bar, Some("recording"));
    bottom_box.append(&action_stack);

    let reply_rev = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .reveal_child(false)
        .build();
    let rk = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .homogeneous(true)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(10)
        .build();
    for lbl in ["🚀 Open Mini App", "📊 Request Poll", "👤 Share Users"] {
        rk.append(&gtk::Button::builder().label(lbl).css_classes(["showcase-reply-btn"]).build());
    }
    reply_rev.set_child(Some(&rk));
    bottom_box.append(&reply_rev);

    let bclamp = adw::Clamp::builder().maximum_size(860).child(&bottom_box).build();
    tv.add_bottom_bar(&bclamp);
    win.set_content(Some(&tv));

    present_and_settle(&win, 140);

    let frames_dir = out_dir.join(".tmp-anim-tour");
    let _ = fs::remove_dir_all(&frames_dir);
    fs::create_dir_all(&frames_dir)?;

    let fps = 24u32;
    let total_frames = 120u32;
    let query_chars = "@gif fedora linux";
    let is_light = Cell::new(false);

    for f in 0..total_frames {
        let t_sec = f as f64 / fps as f64;

        // Keep TGS sticker animating through the whole tour!
        if let Some(anim) = tgs_gift {
            let fc = anim.frame_count().max(1);
            let idx = ((t_sec * anim.frame_rate() as f64) as u32) % fc;
            if let Ok(pixels) = anim.render_frame_rgba(idx as f32, 128, 128) {
                tgs_pic.set_paintable(Some(&pixels.into_memory_texture()));
            }
        }

        // Stage 1 (0..30): Reveal MediaPlayerBar + progress + speed cycle
        if f == 4 {
            player_rev.set_reveal_child(true);
        }
        let frac = ((f as f64 / 120.0) * 0.85 + 0.1).clamp(0.0, 1.0);
        player_prog.set_fraction(frac);
        player_time.set_label(&format!("0:{:02} / 0:18", (frac * 18.0) as u32));
        if f == 16 {
            player_speed_btn.set_label("1.5×");
        } else if f == 28 {
            player_speed_btn.set_label("2×");
        }

        // Stage 2 (30..65): Typing @gif + revealing InlineResultsBar + ReplyKeyboard
        if f >= 30 && f < 68 {
            title.set_subtitle("Stage 2: Inline Bots (@gif) & ReplyKeyboard");
            let typed = ((f - 30) as usize).min(query_chars.len());
            entry_widget.set_text(&query_chars[..typed]);
            if f == 40 {
                inline_rev.set_reveal_child(true);
            }
            if f == 52 {
                reply_rev.set_reveal_child(true);
            }
        }

        // Stage 3 (68..96): Voice Recording mode with pulsing red dot & live timer
        if f == 68 {
            title.set_subtitle("Stage 3: PipeWire/Opus Voice Note Recording");
            inline_rev.set_reveal_child(false);
            reply_rev.set_reveal_child(false);
            action_stack.set_visible_child_name("recording");
        }
        if f >= 68 && f < 96 {
            let sec = 1 + (f - 68) / 8;
            rec_timer.set_label(&format!("0:{sec:02}"));
            rec_dot.set_opacity(if (f / 6) % 2 == 0 { 1.0 } else { 0.3 });
        }

        // Stage 4 (96..120): Switch to Light Adwaita theme live!
        if f == 96 && !is_light.get() {
            is_light.set(true);
            action_stack.set_visible_child_name("compose");
            entry_widget.set_text("");
            title.set_subtitle("Stage 4: Live Dark ↔ Light Adwaita Theme");
            style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
        }

        pump_events_ms(22);
        capture_window_png(&win, &frames_dir.join(format!("frame_{f:04}.png")))?;
    }

    win.close();
    pump_events_ms(60);

    encode_frames_to_webm_and_gif(
        &frames_dir,
        fps,
        &out_dir.join("anim-02-interactive-ui-tour.webm"),
        &out_dir.join("anim-02-interactive-ui-tour.gif"),
    )?;
    let _ = fs::remove_dir_all(&frames_dir);
    Ok(())
}

const SHOWCASE_EXTRA_CSS: &str = r#"
.showcase-bubble {
  border-radius: 16px;
  padding: 10px 14px;
}
.showcase-bubble-in {
  background-color: alpha(currentColor, 0.08);
}
.showcase-bubble-out {
  background-color: alpha(@accent_bg_color, 0.24);
}
.showcase-chat-row {
  border-radius: 10px;
  padding: 6px 8px;
}
.showcase-chat-row-selected {
  background-color: alpha(@accent_bg_color, 0.22);
}
.showcase-unread-pill {
  background-color: @accent_bg_color;
  color: @accent_fg_color;
  border-radius: 999px;
  padding: 1px 7px;
  font-size: 11px;
  font-weight: 700;
}
.showcase-folder-tab {
  padding: 4px 10px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  background-color: alpha(currentColor, 0.06);
}
.showcase-folder-active {
  background-color: @accent_bg_color;
  color: @accent_fg_color;
}
.showcase-player-bar {
  background-color: alpha(@accent_bg_color, 0.10);
  border-bottom: 1px solid alpha(currentColor, 0.10);
}
.showcase-top-strip {
  padding: 6px 14px;
  background-color: alpha(currentColor, 0.04);
  border-bottom: 1px solid alpha(currentColor, 0.08);
}
.showcase-pin-accent {
  background-color: @accent_bg_color;
  border-radius: 99px;
}
.showcase-topics-strip {
  padding: 6px 14px;
  border-bottom: 1px solid alpha(currentColor, 0.08);
}
.showcase-topic-pill {
  padding: 3px 10px;
  border-radius: 999px;
  font-size: 12px;
  background-color: alpha(currentColor, 0.07);
}
.showcase-topic-active {
  background-color: alpha(@accent_bg_color, 0.25);
  color: @accent_color;
  font-weight: 700;
}
.showcase-album-tile {
  border-radius: 10px;
}
.showcase-reaction {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 12px;
  background-color: alpha(currentColor, 0.08);
}
.showcase-reaction-chosen {
  background-color: alpha(@accent_bg_color, 0.28);
  color: @accent_color;
  font-weight: 700;
}
.showcase-speed-pill {
  padding: 1px 6px;
  border-radius: 6px;
  font-size: 11px;
  font-weight: 700;
  background-color: alpha(@accent_bg_color, 0.22);
  color: @accent_color;
}
.showcase-speed-btn {
  font-weight: 700;
  min-width: 42px;
}
.showcase-inline-btn {
  border-radius: 10px;
  padding: 7px 10px;
  background-color: alpha(currentColor, 0.10);
  font-weight: 600;
}
.showcase-inline-btn-accent {
  background-color: alpha(@accent_bg_color, 0.22);
  color: @accent_color;
}
.showcase-inline-panel {
  border-radius: 14px;
  padding: 10px 12px;
  background-color: alpha(currentColor, 0.06);
  border: 1px solid alpha(currentColor, 0.10);
}
.showcase-gif-badge {
  background-color: rgba(0, 0, 0, 0.58);
  color: #ffffff;
  border-radius: 6px;
  padding: 1px 6px;
  font-size: 10px;
  font-weight: 700;
}
.showcase-reply-kbd {
  padding: 8px;
  border-radius: 14px;
  background-color: alpha(currentColor, 0.05);
}
.showcase-reply-btn {
  border-radius: 10px;
  padding: 8px 10px;
  font-weight: 600;
}
.showcase-rec-dot {
  border-radius: 999px;
  background-color: #ef4444;
}
.showcase-badge-pill {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 10px;
  font-weight: 700;
  background-color: alpha(@accent_bg_color, 0.22);
  color: @accent_color;
}
.showcase-sticker-card {
  padding: 14px;
  border-radius: 16px;
  background-color: alpha(currentColor, 0.06);
}
"#;
