//! Real-widget GTK 4 + Libadwaita showcase generator for `telegram-adwaita`.
//!
//! Invoked via `telegram-adwaita --capture-showcase <OUT_DIR>` (requires `--features showcase`).
//! Installs an in-process mock `tdlib::Transport` populated with realistic chats, folders,
//! forum topics, albums, voice notes, polls, animated `.tgs` stickers, bots, and a local
//! WebKitGTK 6.0 Mini App, then drives the actual production UI widgets to capture crisp
//! screenshots and WebM/GIF animations.

mod assets;
mod fixtures;
mod scenes;
mod transport;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use temp_dir::TempDir;

use self::assets::{LocalMiniAppServer, ShowcaseAssets};
use self::fixtures::ShowcaseDataset;
use self::scenes::{run_all_scenes, voice_asset_path, ShowcaseContext};
use self::transport::ShowcaseTransport;
use crate::model;
use crate::ui;
use crate::utils;

/// Entry point called from `main.rs` when `--capture-showcase <DIR>` is passed.
pub(crate) fn run_capture_showcase(out_dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(out_dir)?;

    // Isolate GSettings so showcase runs never read or mutate user desktop preferences.
    std::env::set_var("GSETTINGS_BACKEND", "memory");

    // Register the app's real CSS and bundled Tabler icon resource path — zero fake showcase CSS.
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display)
            .add_resource_path("/io/github/mrcook1e/TelegramAdwaita/icons");

        let provider = gtk::CssProvider::new();
        provider.load_from_resource("/io/github/mrcook1e/TelegramAdwaita/style.css");
        // In GTK 4.24+, standalone CssProviders evaluate `@media (prefers-color-scheme: dark)`
        // using their own `prefers-color-scheme` property. Bind it to GtkSettings just like
        // AdwApplication does so dark/light CSS media queries react live to AdwStyleManager.
        let settings = gtk::Settings::for_display(&display);
        settings
            .bind_property("gtk-interface-color-scheme", &provider, "prefers-color-scheme")
            .sync_create()
            .build();
        settings
            .bind_property("gtk-interface-contrast", &provider, "prefers-contrast")
            .sync_create()
            .build();
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    utils::set_autoplay_animations(true);
    utils::set_time_format_mode(utils::TIME_FORMAT_24H);

    // Hermetic temporary workspace for assets, TDLib session metadata, and WebKit storage.
    let scratch = TempDir::with_prefix("telegram-adwaita-showcase")?;
    let data_dir = scratch.path().join("data");
    let tmp_dir = scratch.path().join("tmp");
    let assets_dir = scratch.path().join("assets");
    fs::create_dir_all(&data_dir)?;
    fs::create_dir_all(&tmp_dir)?;

    utils::init_application_options(utils::ApplicationOptions {
        data_dir: data_dir.clone(),
        ..Default::default()
    });
    utils::init_temp_dir(tmp_dir);

    let generated_assets = ShowcaseAssets::generate(&assets_dir)?;
    let voice_path = voice_asset_path(&generated_assets);
    let mini_app_server = LocalMiniAppServer::start()?;
    let dataset = ShowcaseDataset::build(generated_assets, mini_app_server.url.clone());

    let transport = Arc::new(ShowcaseTransport::new(dataset));
    tdlib::set_transport(transport.clone())
        .map_err(|_| anyhow::anyhow!("TDLib custom transport was already installed"))?;

    // Mount the real `PaplClientManagerView` inside `Adw.ToastOverlay` + `Adw.Window`
    // (the exact same widget hierarchy as `src/ui/window.blp`).
    let client_manager_view = glib::Object::new::<ui::ClientManagerView>();
    let toast_overlay = adw::ToastOverlay::new();
    toast_overlay.set_child(Some(&client_manager_view));

    let main_win = adw::Window::builder()
        .title("Telegram Adwaita")
        .default_width(1280)
        .default_height(800)
        .content(&toast_overlay)
        .build();

    present_and_settle(&main_win, 180);

    let (session_model, session_view) =
        wait_for_ready_session(&client_manager_view, Duration::from_secs(10))?;

    // Wait until folders & main chat list are populated via real TDLib updates.
    wait_until(Duration::from_secs(5), || {
        session_model.main_chat_list().n_items() >= 8
            && session_model.chat_folder_list().n_items() >= 5
    });
    pump_events_ms(220);

    let ctx = ShowcaseContext {
        out_dir,
        main_win: &main_win,
        session_model: &session_model,
        session_view: &session_view,
        mini_app_url: &mini_app_server.url,
        voice_path,
    };

    let result = run_all_scenes(&ctx);

    // Clean teardown: close windows, wake transport, stop TDLib background thread.
    main_win.close();
    pump_events_ms(80);
    transport.shutdown();
    model::ClientManager::shutdown_tdlib_thread();
    drop(mini_app_server);

    result
}

fn wait_for_ready_session(
    view: &ui::ClientManagerView,
    timeout: Duration,
) -> anyhow::Result<(model::ClientStateSession, ui::Session)> {
    let deadline = Instant::now() + timeout;
    let ctx = glib::MainContext::default();
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if let (Some(model), Some(session_view)) = (
            view.client_manager().sessions().into_iter().next(),
            view.active_session(),
        ) {
            return Ok((model, session_view));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("Timed out waiting for ClientStateSession and ui::Session to become ready")
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    let ctx = glib::MainContext::default();
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if pred() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn pump_events_ms(ms: u64) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(8));
    }
    while ctx.iteration(false) {}
}

pub(super) fn present_and_settle(win: &adw::Window, settle_ms: u64) {
    win.present();
    pump_events_ms(settle_ms);
}

fn render_widget_texture(widget: &gtk::Widget) -> anyhow::Result<gdk::Texture> {
    for attempt in 0..12 {
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        let w = widget.width().max(1) as f64;
        let h = widget.height().max(1) as f64;
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w, h);
        if let Some(node) = snapshot.to_node() {
            if let Some(renderer) = widget.native().and_then(|n| n.renderer()) {
                let bounds = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
                return Ok(renderer.render_texture(&node, Some(&bounds)));
            }
        }
        widget.queue_draw();
        pump_events_ms(20 + attempt * 10);
    }
    anyhow::bail!("Empty GSK render node after retries")
}

pub(super) fn capture_window_png(win: &adw::Window, path: &Path) -> anyhow::Result<()> {
    let texture = render_widget_texture(win.upcast_ref::<gtk::Widget>())?;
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
    Ok(())
}

/// Captures `win` together with a live `GtkPopover` (whose `GdkPopup` renders on a
/// separate surface in GTK 4) composited at its exact anchor position above `anchor`.
pub(super) fn capture_window_with_popover_png(
    win: &adw::Window,
    popover: &gtk::Widget,
    anchor: &gtk::Widget,
    path: &Path,
) -> anyhow::Result<()> {
    let win_widget = win.upcast_ref::<gtk::Widget>();
    let base_tex = render_widget_texture(win_widget)?;
    let pop_tex = render_widget_texture(popover)?;

    let w = base_tex.width().max(1) as f32;
    let h = base_tex.height().max(1) as f32;
    let pw = pop_tex.width().max(1) as f32;
    let ph = pop_tex.height().max(1) as f32;

    // Position the popover directly above the real emoji button inside the window.
    let (px, py) = if let Some(bounds) = anchor.compute_bounds(win_widget) {
        let right = (bounds.x() + bounds.width() + 24.0).min(w - 14.0);
        let x = (right - pw).clamp(12.0, (w - pw - 12.0).max(12.0));
        let y = (bounds.y() - ph - 6.0).clamp(12.0, (h - ph - 12.0).max(12.0));
        (x, y)
    } else {
        ((w - pw - 20.0).max(12.0), (h - ph - 68.0).max(12.0))
    };

    let snapshot = gtk::Snapshot::new();
    snapshot.append_texture(&base_tex, &graphene::Rect::new(0.0, 0.0, w, h));
    snapshot.append_texture(&pop_tex, &graphene::Rect::new(px, py, pw, ph));

    let Some(node) = snapshot.to_node() else {
        base_tex.save_to_png(path)?;
        return Ok(());
    };
    let Some(renderer) = win_widget.native().and_then(|n| n.renderer()) else {
        base_tex.save_to_png(path)?;
        return Ok(());
    };
    let composite = renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, w, h)));
    composite.save_to_png(path)?;
    eprintln!(
        "showcase: saved {} ({}x{})",
        path.display(),
        composite.width(),
        composite.height()
    );
    Ok(())
}

/// Captures a secondary real window (`WebAppWindow`, `ChatInfoWindow`) centered with a
/// native Libadwaita elevation shadow over a subtly dimmed `bg_win`, preserving a uniform
/// 16:10 (`1280x800`) aspect ratio across the entire showcase gallery.
pub(super) fn capture_centered_overlay_png(
    bg_win: &adw::Window,
    fg_win: &adw::Window,
    path: &Path,
) -> anyhow::Result<()> {
    let bg_widget = bg_win.upcast_ref::<gtk::Widget>();
    let fg_widget = fg_win.upcast_ref::<gtk::Widget>();
    let bg_tex = render_widget_texture(bg_widget)?;
    let fg_tex = render_widget_texture(fg_widget)?;

    let w = bg_tex.width().max(1) as f32;
    let h = bg_tex.height().max(1) as f32;
    let max_fw = w - 80.0;
    let max_fh = h - 56.0;
    let scale = (max_fw / fg_tex.width().max(1) as f32)
        .min(max_fh / fg_tex.height().max(1) as f32)
        .min(1.0);
    let fw = (fg_tex.width() as f32 * scale).round();
    let fh = (fg_tex.height() as f32 * scale).round();
    let fx = ((w - fw) * 0.5).round();
    let fy = ((h - fh) * 0.5).round();

    let bg_rect = graphene::Rect::new(0.0, 0.0, w, h);
    let fg_rect = graphene::Rect::new(fx, fy, fw, fh);
    let rounded = gtk::gsk::RoundedRect::from_rect(fg_rect, 14.0);

    let snapshot = gtk::Snapshot::new();
    snapshot.append_texture(&bg_tex, &bg_rect);
    snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.42), &bg_rect);
    snapshot.append_outset_shadow(
        &rounded,
        &gdk::RGBA::new(0.0, 0.0, 0.0, 0.45),
        0.0,
        10.0,
        2.0,
        28.0,
    );
    snapshot.push_rounded_clip(&rounded);
    snapshot.append_texture(&fg_tex, &fg_rect);
    snapshot.pop();
    snapshot.append_border(
        &rounded,
        &[1.0, 1.0, 1.0, 1.0],
        &[
            gdk::RGBA::new(1.0, 1.0, 1.0, 0.14),
            gdk::RGBA::new(1.0, 1.0, 1.0, 0.14),
            gdk::RGBA::new(1.0, 1.0, 1.0, 0.14),
            gdk::RGBA::new(1.0, 1.0, 1.0, 0.14),
        ],
    );

    let Some(node) = snapshot.to_node() else {
        bg_tex.save_to_png(path)?;
        return Ok(());
    };
    let Some(renderer) = bg_widget.native().and_then(|n| n.renderer()) else {
        bg_tex.save_to_png(path)?;
        return Ok(());
    };
    let composite = renderer.render_texture(&node, Some(&bg_rect));
    composite.save_to_png(path)?;
    eprintln!(
        "showcase: saved {} ({}x{})",
        path.display(),
        composite.width(),
        composite.height()
    );
    Ok(())
}

pub(super) fn encode_frames_to_gif(
    frames_dir: &Path,
    fps: u32,
    gif_path: &Path,
) -> anyhow::Result<()> {
    let mut gif_frames: Vec<PathBuf> = fs::read_dir(frames_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .collect();
    gif_frames.sort();

    let step = 2usize;
    let eff_fps = (fps / step as u32).max(1);
    let delay_cs = (100 / eff_fps).max(4);

    let mut cmd = Command::new("magick");
    cmd.args(["-delay", &delay_cs.to_string(), "-loop", "0"]);
    for frame in gif_frames.iter().step_by(step) {
        cmd.arg(frame);
    }
    if let Some(gif_str) = gif_path.to_str() {
        // Exact 16:10 dimensions matching our 1280x800 showcase screenshots.
        cmd.args(["-resize", "880x550!", "-layers", "Optimize", gif_str]);
    } else {
        anyhow::bail!("Non-UTF-8 GIF path: {}", gif_path.display());
    }
    let gif_status = cmd.status()?;
    if !gif_status.success() {
        anyhow::bail!("magick failed encoding {}", gif_path.display());
    }
    eprintln!("showcase: encoded {}", gif_path.display());
    Ok(())
}

// Re-export `gio` check helper unused warning guard
#[allow(dead_code)]
fn _ensure_list_model_import(_: &impl IsA<gio::ListModel>) {}
