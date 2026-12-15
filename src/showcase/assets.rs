//! Procedural realistic visual assets, TGS sticker fixtures, and local Mini App
//! HTTP host for the real-widget showcase generator.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use flate2::write::GzEncoder;
use flate2::Compression;
use gtk::cairo;

/// Pre-generated local files indexed by TDLib `file_id`.
#[derive(Debug, Clone)]
pub(super) struct ShowcaseAsset {
    pub(super) path: PathBuf,
    pub(super) size: i64,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) minithumbnail_jpeg: Vec<u8>,
}

/// Collection of all local media, avatars, and TGS sticker fixtures on disk.
#[derive(Debug, Clone)]
pub(super) struct ShowcaseAssets {
    pub(super) by_id: HashMap<i32, ShowcaseAsset>,
}

// Well-known file IDs shared between `assets.rs`, `fixtures.rs`, and `transport.rs`.
pub(super) const FILE_PHOTO_ALPINE: i32 = 50_001;
pub(super) const FILE_PHOTO_LIGHTHOUSE: i32 = 50_002;
pub(super) const FILE_PHOTO_WORKSPACE: i32 = 50_003;
pub(super) const FILE_PHOTO_LISBON: i32 = 50_004;
pub(super) const FILE_PHOTO_COFFEE: i32 = 50_005;
pub(super) const FILE_PHOTO_AURORA: i32 = 50_006;

pub(super) const FILE_AVATAR_ME: i32 = 51_001;
pub(super) const FILE_AVATAR_DESIGN: i32 = 51_002;
pub(super) const FILE_AVATAR_ELENA: i32 = 51_003;
pub(super) const FILE_AVATAR_BOT: i32 = 51_004;
pub(super) const FILE_AVATAR_GNOME: i32 = 51_005;
pub(super) const FILE_AVATAR_MARCUS: i32 = 51_006;
pub(super) const FILE_AVATAR_LISBON: i32 = 51_007;
pub(super) const FILE_AVATAR_RUST: i32 = 51_008;

pub(super) const FILE_STICKER_STARS: i32 = 52_001;
pub(super) const FILE_STICKER_GIFT: i32 = 52_002;
pub(super) const FILE_STICKER_SENT: i32 = 52_003;
pub(super) const FILE_STICKER_COMPASS: i32 = 52_004;
pub(super) const FILE_STICKER_SPARKLE: i32 = 52_005;

pub(super) const FILE_VOICE_DESIGN: i32 = 53_001;
pub(super) const FILE_DOC_SPEC: i32 = 53_002;

impl ShowcaseAssets {
    pub(super) fn generate(dir: &Path) -> anyhow::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut by_id = HashMap::new();

        // Rich scenic / illustrative photos (portrait hero + crisp 4:3 landscapes)
        by_id.insert(
            FILE_PHOTO_ALPINE,
            render_png(dir, "alpine_sunset.png", 540, 680, draw_alpine_sunset)?,
        );
        by_id.insert(
            FILE_PHOTO_LIGHTHOUSE,
            render_png(dir, "coastal_lighthouse.png", 640, 480, draw_lighthouse)?,
        );
        by_id.insert(
            FILE_PHOTO_WORKSPACE,
            render_png(dir, "workspace_desk.png", 640, 480, draw_workspace)?,
        );
        by_id.insert(
            FILE_PHOTO_LISBON,
            render_png(dir, "lisbon_tram.png", 640, 480, draw_lisbon_street)?,
        );
        by_id.insert(
            FILE_PHOTO_COFFEE,
            render_png(dir, "coffee_bar.png", 640, 480, draw_coffee_pourover)?,
        );
        by_id.insert(
            FILE_PHOTO_AURORA,
            render_png(dir, "arctic_aurora.png", 640, 480, draw_arctic_aurora)?,
        );

        // Clean illustrated avatars for chats, groups, channels, and bots
        by_id.insert(
            FILE_AVATAR_ME,
            render_png(dir, "avatar_me.png", 160, 160, |cr, w, h| {
                draw_portrait_avatar(cr, w, h, (0.14, 0.38, 0.72), (0.24, 0.62, 0.92), (0.93, 0.75, 0.63), (0.16, 0.19, 0.27))
            })?,
        );
        by_id.insert(
            FILE_AVATAR_DESIGN,
            render_png(dir, "avatar_design.png", 160, 160, draw_design_group_avatar)?,
        );
        by_id.insert(
            FILE_AVATAR_ELENA,
            render_png(dir, "avatar_elena.png", 160, 160, |cr, w, h| {
                draw_portrait_avatar(cr, w, h, (0.76, 0.30, 0.44), (0.95, 0.56, 0.42), (0.96, 0.80, 0.71), (0.28, 0.16, 0.14))
            })?,
        );
        by_id.insert(
            FILE_AVATAR_BOT,
            render_png(dir, "avatar_bot.png", 160, 160, draw_bot_avatar)?,
        );
        by_id.insert(
            FILE_AVATAR_GNOME,
            render_png(dir, "avatar_gnome.png", 160, 160, draw_gnome_channel_avatar)?,
        );
        by_id.insert(
            FILE_AVATAR_MARCUS,
            render_png(dir, "avatar_marcus.png", 160, 160, |cr, w, h| {
                draw_portrait_avatar(cr, w, h, (0.12, 0.56, 0.52), (0.22, 0.78, 0.66), (0.82, 0.63, 0.50), (0.12, 0.14, 0.18))
            })?,
        );
        by_id.insert(
            FILE_AVATAR_LISBON,
            render_png(dir, "avatar_lisbon.png", 160, 160, draw_lisbon_street)?,
        );
        by_id.insert(
            FILE_AVATAR_RUST,
            render_png(dir, "avatar_rust.png", 160, 160, draw_rust_channel_avatar)?,
        );

        // Animated TGS stickers: prefer real Telegram Lottie fixtures when available,
        // otherwise generate self-contained valid gzipped Lottie `.tgs` animations.
        let tgs_specs = [
            (FILE_STICKER_STARS, "sticker_stars.tgs", &["Animations/YourStars.tgs"][..], FallbackKind::Star),
            (FILE_STICKER_GIFT, "sticker_gift.tgs", &["Toasts/Gift.tgs"][..], FallbackKind::Heart),
            (FILE_STICKER_SENT, "sticker_sent.tgs", &["Toasts/StarsSent.tgs"][..], FallbackKind::Sparkle),
            (FILE_STICKER_COMPASS, "sticker_compass.tgs", &["Animations/Compass.tgs", "Animations/ChatListFolders.tgs"][..], FallbackKind::Compass),
            (FILE_STICKER_SPARKLE, "sticker_voice.tgs", &["Animations/VoiceStart.tgs", "Animations/CloudUpdate.tgs"][..], FallbackKind::Wave),
        ];
        for (file_id, out_name, candidates, fallback) in tgs_specs {
            by_id.insert(
                file_id,
                prepare_tgs_asset(dir, out_name, candidates, fallback)?,
            );
        }

        // Tiny valid silent placeholder files for voice note & document
        let voice_path = dir.join("voice_update.ogg");
        fs::write(&voice_path, b"OggS\x00\x02showcase-voice-placeholder")?;
        by_id.insert(
            FILE_VOICE_DESIGN,
            ShowcaseAsset {
                size: 42_680,
                path: voice_path,
                width: 0,
                height: 0,
                minithumbnail_jpeg: Vec::new(),
            },
        );

        let doc_path = dir.join("Q4-Design-Tokens.pdf");
        fs::write(&doc_path, b"%PDF-1.4\n% showcase placeholder\n")?;
        by_id.insert(
            FILE_DOC_SPEC,
            ShowcaseAsset {
                size: 1_842_300,
                path: doc_path,
                width: 0,
                height: 0,
                minithumbnail_jpeg: Vec::new(),
            },
        );

        Ok(Self { by_id })
    }

    pub(super) fn get(&self, file_id: i32) -> Option<&ShowcaseAsset> {
        self.by_id.get(&file_id)
    }
}

fn tgs_fixtures_dir() -> PathBuf {
    std::env::var("TELEGRAM_TGS_FIXTURES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../_tg-refs/Unigram/Telegram/Assets"))
}

#[derive(Clone, Copy)]
enum FallbackKind {
    Star,
    Heart,
    Sparkle,
    Compass,
    Wave,
}

fn prepare_tgs_asset(
    dir: &Path,
    out_name: &str,
    candidates: &[&str],
    fallback: FallbackKind,
) -> anyhow::Result<ShowcaseAsset> {
    let dest = dir.join(out_name);
    let base = tgs_fixtures_dir();
    let mut copied = false;
    for rel in candidates {
        let src = base.join(rel);
        if src.exists() {
            fs::copy(&src, &dest)?;
            copied = true;
            break;
        }
    }
    if !copied {
        let json = build_fallback_lottie_json(fallback);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(json.as_bytes())?;
        let compressed = encoder.finish()?;
        fs::write(&dest, compressed)?;
    }
    let size = fs::metadata(&dest)?.len() as i64;
    Ok(ShowcaseAsset {
        path: dest,
        size,
        width: 512,
        height: 512,
        minithumbnail_jpeg: Vec::new(),
    })
}

/// Generates a minimal, valid Lottie 5.5 JSON animation that `tlottie` rasterizes cleanly.
fn build_fallback_lottie_json(kind: FallbackKind) -> String {
    let (r, g, b, r2, g2, b2) = match kind {
        FallbackKind::Star => (0.99, 0.74, 0.16, 0.96, 0.48, 0.12),
        FallbackKind::Heart => (0.95, 0.28, 0.44, 0.99, 0.52, 0.62),
        FallbackKind::Sparkle => (0.32, 0.62, 0.98, 0.56, 0.36, 0.96),
        FallbackKind::Compass => (0.16, 0.74, 0.62, 0.14, 0.52, 0.88),
        FallbackKind::Wave => (0.24, 0.56, 0.96, 0.18, 0.80, 0.74),
    };
    format!(
        r#"{{
  "v":"5.5.2","fr":60,"ip":0,"op":120,"w":512,"h":512,"nm":"ShowcaseSticker","ddd":0,"assets":[],
  "layers":[
    {{
      "ddd":0,"ind":1,"ty":4,"nm":"Badge","sr":1,
      "ks":{{
        "o":{{"a":0,"k":100}},
        "r":{{"a":1,"k":[{{"t":0,"s":[-12]}},{{"t":60,"s":[12]}},{{"t":120,"s":[-12]}}]}},
        "p":{{"a":1,"k":[{{"t":0,"s":[256,266,0]}},{{"t":60,"s":[256,242,0]}},{{"t":120,"s":[256,266,0]}}]}},
        "a":{{"a":0,"k":[0,0,0]}},
        "s":{{"a":1,"k":[{{"t":0,"s":[92,92,100]}},{{"t":60,"s":[108,108,100]}},{{"t":120,"s":[92,92,100]}}]}}
      }},
      "shapes":[
        {{"ty":"sr","sy":1,"d":1,"pt":{{"a":0,"k":5}},"p":{{"a":0,"k":[0,0]}},"r":{{"a":0,"k":0}},"ir":{{"a":0,"k":86}},"is":{{"a":0,"k":18}},"or":{{"a":0,"k":178}},"os":{{"a":0,"k":24}},"nm":"Star"}},
        {{"ty":"fl","c":{{"a":0,"k":[{r},{g},{b},1]}},"o":{{"a":0,"k":100}},"nm":"Fill"}},
        {{"ty":"el","p":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[118,118]}},"nm":"Core"}},
        {{"ty":"fl","c":{{"a":0,"k":[{r2},{g2},{b2},1]}},"o":{{"a":0,"k":88}},"nm":"CoreFill"}}
      ],
      "ip":0,"op":120,"st":0
    }}
  ]
}}"#
    )
}

fn render_png<F>(
    dir: &Path,
    filename: &str,
    width: i32,
    height: i32,
    draw: F,
) -> anyhow::Result<ShowcaseAsset>
where
    F: FnOnce(&cairo::Context, f64, f64),
{
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    {
        let cr = cairo::Context::new(&surface)?;
        cr.set_antialias(cairo::Antialias::Best);
        draw(&cr, width as f64, height as f64);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data()?;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height as usize {
        let row_src = &data[y * stride..y * stride + width as usize * 4];
        let row_dst = &mut rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
        for x in 0..width as usize {
            let s = x * 4;
            // Cairo ARgb32 on little-endian stores premultiplied [B, G, R, A].
            let a = row_src[s + 3];
            let (r, g, b) = if a == 0 {
                (0, 0, 0)
            } else if a == 255 {
                (row_src[s + 2], row_src[s + 1], row_src[s])
            } else {
                let af = a as f32 / 255.0;
                (
                    (row_src[s + 2] as f32 / af).clamp(0.0, 255.0) as u8,
                    (row_src[s + 1] as f32 / af).clamp(0.0, 255.0) as u8,
                    (row_src[s] as f32 / af).clamp(0.0, 255.0) as u8,
                )
            };
            row_dst[s] = r;
            row_dst[s + 1] = g;
            row_dst[s + 2] = b;
            row_dst[s + 3] = a;
        }
    }
    drop(data);

    let img = image::RgbaImage::from_raw(width as u32, height as u32, rgba)
        .ok_or_else(|| anyhow::anyhow!("Invalid RGBA buffer dimensions for {filename}"))?;
    let path = dir.join(filename);
    img.save_with_format(&path, image::ImageFormat::Png)?;
    let size = fs::metadata(&path)?.len() as i64;

    // Encode a compact 40px JPEG minithumbnail for real `PaplSidebarMiniThumbnail` & blur placeholders.
    let minithumbnail_jpeg = build_minithumbnail_jpeg(&image::DynamicImage::ImageRgba8(img))
        .unwrap_or_default();

    Ok(ShowcaseAsset {
        path,
        size,
        width,
        height,
        minithumbnail_jpeg,
    })
}

fn build_minithumbnail_jpeg(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let thumb = img.thumbnail(40, 40).to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(thumb)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(out.into_inner())
}

// =============================================================================
// High-craft procedural scenic illustrations (Cairo vector + soft lighting)
// =============================================================================

fn draw_alpine_sunset(cr: &cairo::Context, w: f64, h: f64) {
    // Twilight alpine sky
    let sky = cairo::LinearGradient::new(0.0, 0.0, 0.0, h * 0.66);
    sky.add_color_stop_rgb(0.0, 0.11, 0.14, 0.30);
    sky.add_color_stop_rgb(0.38, 0.34, 0.25, 0.45);
    sky.add_color_stop_rgb(0.72, 0.85, 0.43, 0.38);
    sky.add_color_stop_rgb(1.0, 0.98, 0.74, 0.46);
    let _ = cr.set_source(&sky);
    cr.rectangle(0.0, 0.0, w, h * 0.66);
    let _ = cr.fill();

    // Subtle stars in upper twilight
    for &(sx, sy, sr, sa) in &[
        (0.14, 0.08, 1.5, 0.7),
        (0.28, 0.13, 1.2, 0.55),
        (0.42, 0.06, 1.8, 0.75),
        (0.67, 0.11, 1.4, 0.65),
        (0.81, 0.07, 1.6, 0.8),
        (0.90, 0.16, 1.1, 0.5),
    ] {
        cr.set_source_rgba(1.0, 0.98, 0.92, sa);
        cr.arc(w * sx, h * sy, sr, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    // Setting sun + atmospheric glow
    let sun_x = w * 0.56;
    let sun_y = h * 0.44;
    let glow = cairo::RadialGradient::new(sun_x, sun_y, 12.0, sun_x, sun_y, w * 0.42);
    glow.add_color_stop_rgba(0.0, 1.0, 0.94, 0.76, 0.95);
    glow.add_color_stop_rgba(0.3, 1.0, 0.74, 0.42, 0.42);
    glow.add_color_stop_rgba(1.0, 1.0, 0.55, 0.32, 0.0);
    let _ = cr.set_source(&glow);
    cr.rectangle(0.0, 0.0, w, h * 0.7);
    let _ = cr.fill();

    cr.set_source_rgb(1.0, 0.96, 0.84);
    cr.arc(sun_x, sun_y, w * 0.085, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Soft clouds
    cr.set_source_rgba(1.0, 0.82, 0.68, 0.28);
    draw_cloud(cr, w * 0.22, h * 0.27, w * 0.24, 24.0);
    draw_cloud(cr, w * 0.76, h * 0.31, w * 0.22, 20.0);

    // Distant ridge
    cr.move_to(0.0, h * 0.66);
    for &(px, py) in &[
        (0.0, 0.54),
        (0.14, 0.43),
        (0.28, 0.49),
        (0.45, 0.36),
        (0.61, 0.47),
        (0.79, 0.38),
        (1.0, 0.50),
    ] {
        cr.line_to(w * px, h * py);
    }
    cr.line_to(w, h * 0.66);
    cr.close_path();
    let m1 = cairo::LinearGradient::new(0.0, h * 0.35, 0.0, h * 0.66);
    m1.add_color_stop_rgb(0.0, 0.37, 0.26, 0.43);
    m1.add_color_stop_rgb(1.0, 0.22, 0.17, 0.30);
    let _ = cr.set_source(&m1);
    let _ = cr.fill();

    // Closer mountain range with warm sunlit facet
    cr.move_to(0.0, h * 0.66);
    for &(px, py) in &[
        (0.0, 0.58),
        (0.19, 0.46),
        (0.37, 0.57),
        (0.54, 0.49),
        (0.73, 0.42),
        (0.91, 0.53),
        (1.0, 0.51),
    ] {
        cr.line_to(w * px, h * py);
    }
    cr.line_to(w, h * 0.66);
    cr.close_path();
    cr.set_source_rgb(0.14, 0.13, 0.24);
    let _ = cr.fill();

    // Alpine lake reflection
    let lake = cairo::LinearGradient::new(0.0, h * 0.66, 0.0, h);
    lake.add_color_stop_rgb(0.0, 0.42, 0.28, 0.39);
    lake.add_color_stop_rgb(0.35, 0.22, 0.20, 0.34);
    lake.add_color_stop_rgb(1.0, 0.08, 0.10, 0.18);
    let _ = cr.set_source(&lake);
    cr.rectangle(0.0, h * 0.66, w, h * 0.34);
    let _ = cr.fill();

    // Shimmering sun reflection on lake
    for i in 0..16 {
        let t = i as f64 / 15.0;
        let ry = h * (0.68 + t * 0.26);
        let rw = w * (0.20 - t * 0.11).max(0.03) * (1.0 + 0.18 * (i as f64 * 1.9).sin());
        cr.set_source_rgba(1.0, 0.80, 0.52, (0.55 - t * 0.42).max(0.08));
        cr.rectangle(sun_x - rw * 0.5, ry, rw, 3.0 + t * 2.0);
        let _ = cr.fill();
    }

    // Foreground evergreen silhouettes
    cr.set_source_rgb(0.05, 0.07, 0.12);
    for &(tx, th) in &[
        (0.05, 0.22),
        (0.11, 0.18),
        (0.17, 0.13),
        (0.84, 0.14),
        (0.90, 0.20),
        (0.96, 0.25),
    ] {
        draw_pine(cr, w * tx, h, h * th);
    }
}

fn draw_lighthouse(cr: &cairo::Context, w: f64, h: f64) {
    let sky = cairo::LinearGradient::new(0.0, 0.0, 0.0, h * 0.62);
    sky.add_color_stop_rgb(0.0, 0.20, 0.48, 0.78);
    sky.add_color_stop_rgb(0.65, 0.49, 0.76, 0.90);
    sky.add_color_stop_rgb(1.0, 0.88, 0.93, 0.95);
    let _ = cr.set_source(&sky);
    cr.rectangle(0.0, 0.0, w, h * 0.62);
    let _ = cr.fill();

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
    draw_cloud(cr, w * 0.26, h * 0.22, 130.0, 32.0);
    draw_cloud(cr, w * 0.74, h * 0.18, 110.0, 26.0);

    // Ocean
    let sea = cairo::LinearGradient::new(0.0, h * 0.62, 0.0, h);
    sea.add_color_stop_rgb(0.0, 0.10, 0.44, 0.58);
    sea.add_color_stop_rgb(1.0, 0.05, 0.22, 0.34);
    let _ = cr.set_source(&sea);
    cr.rectangle(0.0, h * 0.62, w, h * 0.38);
    let _ = cr.fill();

    // Wave glints
    cr.set_source_rgba(0.82, 0.95, 0.98, 0.26);
    for i in 0..14 {
        let x = ((i * 97) % 560) as f64 + 30.0;
        let y = h * 0.66 + (i as f64) * 11.0;
        cr.rectangle(x, y, 42.0 + (i % 3) as f64 * 16.0, 2.2);
        let _ = cr.fill();
    }

    // Sailboat on left
    cr.set_source_rgb(0.97, 0.97, 0.95);
    cr.move_to(w * 0.25, h * 0.66);
    cr.line_to(w * 0.25, h * 0.50);
    cr.line_to(w * 0.32, h * 0.64);
    cr.close_path();
    let _ = cr.fill();
    cr.set_source_rgb(0.18, 0.22, 0.28);
    cr.move_to(w * 0.21, h * 0.66);
    cr.line_to(w * 0.33, h * 0.66);
    cr.line_to(w * 0.31, h * 0.69);
    cr.line_to(w * 0.23, h * 0.69);
    cr.close_path();
    let _ = cr.fill();

    // Rocky headland cliff on right
    cr.set_source_rgb(0.24, 0.28, 0.32);
    cr.move_to(w * 0.52, h);
    cr.line_to(w * 0.60, h * 0.66);
    cr.line_to(w * 0.72, h * 0.58);
    cr.line_to(w, h * 0.60);
    cr.line_to(w, h);
    cr.close_path();
    let _ = cr.fill();

    // Lighthouse tower (red & white stripes)
    let lx = w * 0.73;
    let base_y = h * 0.59;
    let top_y = h * 0.27;
    for stripe in 0..5 {
        let t0 = stripe as f64 / 5.0;
        let t1 = (stripe + 1) as f64 / 5.0;
        let y0 = base_y - (base_y - top_y) * t0;
        let y1 = base_y - (base_y - top_y) * t1;
        let hw0 = 24.0 - 9.0 * t0;
        let hw1 = 24.0 - 9.0 * t1;
        if stripe % 2 == 0 {
            cr.set_source_rgb(0.95, 0.96, 0.97);
        } else {
            cr.set_source_rgb(0.84, 0.24, 0.22);
        }
        cr.move_to(lx - hw0, y0);
        cr.line_to(lx + hw0, y0);
        cr.line_to(lx + hw1, y1);
        cr.line_to(lx - hw1, y1);
        cr.close_path();
        let _ = cr.fill();
    }

    // Lantern & warm beacon glow
    let beacon = cairo::RadialGradient::new(lx, top_y - 10.0, 4.0, lx, top_y - 10.0, 82.0);
    beacon.add_color_stop_rgba(0.0, 1.0, 0.96, 0.70, 0.95);
    beacon.add_color_stop_rgba(0.35, 1.0, 0.88, 0.45, 0.35);
    beacon.add_color_stop_rgba(1.0, 1.0, 0.88, 0.45, 0.0);
    let _ = cr.set_source(&beacon);
    cr.arc(lx, top_y - 10.0, 82.0, 0.0, 2.0 * PI);
    let _ = cr.fill();

    cr.set_source_rgb(0.16, 0.19, 0.24);
    cr.rectangle(lx - 17.0, top_y - 20.0, 34.0, 20.0);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 0.95, 0.65);
    cr.rectangle(lx - 11.0, top_y - 16.0, 22.0, 13.0);
    let _ = cr.fill();
    cr.set_source_rgb(0.84, 0.24, 0.22);
    cr.arc(lx, top_y - 20.0, 16.0, PI, 2.0 * PI);
    let _ = cr.fill();
}

fn draw_workspace(cr: &cairo::Context, w: f64, h: f64) {
    // Cozy warm studio wall with ambient desk lamp glow
    let wall = cairo::LinearGradient::new(0.0, 0.0, w, h * 0.72);
    wall.add_color_stop_rgb(0.0, 0.13, 0.14, 0.18);
    wall.add_color_stop_rgb(1.0, 0.19, 0.17, 0.21);
    let _ = cr.set_source(&wall);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    let lamp = cairo::RadialGradient::new(w * 0.82, h * 0.24, 10.0, w * 0.82, h * 0.24, w * 0.55);
    lamp.add_color_stop_rgba(0.0, 1.0, 0.78, 0.48, 0.34);
    lamp.add_color_stop_rgba(1.0, 1.0, 0.68, 0.38, 0.0);
    let _ = cr.set_source(&lamp);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Warm oak desk surface
    let desk = cairo::LinearGradient::new(0.0, h * 0.70, 0.0, h);
    desk.add_color_stop_rgb(0.0, 0.39, 0.27, 0.19);
    desk.add_color_stop_rgb(1.0, 0.25, 0.17, 0.12);
    let _ = cr.set_source(&desk);
    cr.rectangle(0.0, h * 0.70, w, h * 0.30);
    let _ = cr.fill();

    // Monitor stand + ultrawide display
    cr.set_source_rgb(0.28, 0.30, 0.34);
    cr.rectangle(w * 0.45, h * 0.62, w * 0.10, h * 0.12);
    let _ = cr.fill();
    fill_rounded_rect(cr, w * 0.37, h * 0.73, w * 0.26, 12.0, 6.0, (0.24, 0.26, 0.30, 1.0));

    // Monitor bezel
    fill_rounded_rect(cr, w * 0.14, h * 0.14, w * 0.72, h * 0.50, 14.0, (0.08, 0.09, 0.11, 1.0));
    // Screen canvas (Adwaita dark IDE UI)
    fill_rounded_rect(cr, w * 0.155, h * 0.16, w * 0.69, h * 0.46, 8.0, (0.12, 0.13, 0.16, 1.0));
    // Sidebar panel inside screen
    fill_rounded_rect(cr, w * 0.165, h * 0.18, w * 0.15, h * 0.42, 6.0, (0.16, 0.17, 0.21, 1.0));

    // Syntax-highlighted code bars on screen
    let code_lines = [
        (0.35, 0.22, 0.18, (0.38, 0.68, 0.98)),
        (0.35, 0.26, 0.28, (0.72, 0.56, 0.96)),
        (0.38, 0.30, 0.24, (0.32, 0.82, 0.62)),
        (0.38, 0.34, 0.34, (0.94, 0.68, 0.34)),
        (0.38, 0.38, 0.20, (0.86, 0.88, 0.92)),
        (0.35, 0.44, 0.30, (0.38, 0.68, 0.98)),
        (0.38, 0.48, 0.26, (0.94, 0.46, 0.54)),
        (0.38, 0.52, 0.18, (0.32, 0.82, 0.62)),
    ];
    for &(lx, ly, lw, (r, g, b)) in &code_lines {
        fill_rounded_rect(cr, w * lx, h * ly, w * lw, 8.0, 4.0, (r, g, b, 0.92));
    }

    // Mechanical keyboard
    fill_rounded_rect(cr, w * 0.24, h * 0.79, w * 0.42, h * 0.12, 8.0, (0.16, 0.17, 0.20, 1.0));
    for row in 0..3 {
        for col in 0..10 {
            let kx = w * 0.258 + col as f64 * (w * 0.038);
            let ky = h * 0.808 + row as f64 * 14.0;
            let color = if row == 2 && col == 9 {
                (0.21, 0.52, 0.89, 1.0)
            } else {
                (0.28, 0.30, 0.35, 1.0)
            };
            fill_rounded_rect(cr, kx, ky, w * 0.031, 10.0, 2.5, color);
        }
    }

    // Ceramic coffee mug on desk right
    fill_rounded_rect(cr, w * 0.76, h * 0.74, 44.0, 54.0, 9.0, (0.92, 0.89, 0.84, 1.0));
    cr.set_source_rgb(0.92, 0.89, 0.84);
    cr.set_line_width(6.0);
    cr.arc(w * 0.76 + 44.0, h * 0.74 + 26.0, 12.0, -PI * 0.5, PI * 0.5);
    let _ = cr.stroke();
}

fn draw_lisbon_street(cr: &cairo::Context, w: f64, h: f64) {
    // Golden Mediterranean afternoon sky
    let sky = cairo::LinearGradient::new(0.0, 0.0, 0.0, h * 0.55);
    sky.add_color_stop_rgb(0.0, 0.24, 0.52, 0.84);
    sky.add_color_stop_rgb(0.7, 0.65, 0.81, 0.92);
    sky.add_color_stop_rgb(1.0, 0.98, 0.87, 0.70);
    let _ = cr.set_source(&sky);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Terracotta & pastel facades
    cr.set_source_rgb(0.89, 0.58, 0.44);
    cr.rectangle(0.0, h * 0.14, w * 0.32, h * 0.62);
    let _ = cr.fill();
    cr.set_source_rgb(0.93, 0.80, 0.56);
    cr.rectangle(w * 0.32, h * 0.22, w * 0.34, h * 0.54);
    let _ = cr.fill();
    cr.set_source_rgb(0.42, 0.64, 0.78);
    cr.rectangle(w * 0.66, h * 0.16, w * 0.34, h * 0.60);
    let _ = cr.fill();

    // Red clay rooflines
    cr.set_source_rgb(0.68, 0.27, 0.20);
    cr.rectangle(0.0, h * 0.12, w * 0.33, h * 0.04);
    cr.rectangle(w * 0.31, h * 0.20, w * 0.36, h * 0.04);
    cr.rectangle(w * 0.65, h * 0.14, w * 0.35, h * 0.04);
    let _ = cr.fill();

    // Arched windows
    for col in 0..8 {
        let wx = w * 0.06 + col as f64 * (w * 0.118);
        for row in 0..2 {
            let wy = h * (0.28 + row as f64 * 0.18);
            fill_rounded_rect(cr, wx, wy, w * 0.055, h * 0.11, 8.0, (0.20, 0.25, 0.33, 0.88));
        }
    }

    // Cobblestone street
    let road = cairo::LinearGradient::new(0.0, h * 0.74, 0.0, h);
    road.add_color_stop_rgb(0.0, 0.44, 0.42, 0.40);
    road.add_color_stop_rgb(1.0, 0.27, 0.26, 0.28);
    let _ = cr.set_source(&road);
    cr.rectangle(0.0, h * 0.74, w, h * 0.26);
    let _ = cr.fill();

    // Iconic yellow Tram 28
    fill_rounded_rect(cr, w * 0.32, h * 0.48, w * 0.36, h * 0.33, 18.0, (0.96, 0.76, 0.15, 1.0));
    fill_rounded_rect(cr, w * 0.32, h * 0.48, w * 0.36, h * 0.14, 14.0, (0.96, 0.95, 0.90, 1.0));
    for i in 0..3 {
        let x = w * 0.35 + i as f64 * (w * 0.105);
        fill_rounded_rect(cr, x, h * 0.51, w * 0.085, h * 0.095, 6.0, (0.18, 0.26, 0.34, 0.92));
    }
    // Glowing headlamp
    cr.set_source_rgb(1.0, 0.97, 0.80);
    cr.arc(w * 0.50, h * 0.71, 11.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
}

fn draw_coffee_pourover(cr: &cairo::Context, w: f64, h: f64) {
    let bg = cairo::LinearGradient::new(0.0, 0.0, w, h);
    bg.add_color_stop_rgb(0.0, 0.16, 0.11, 0.09);
    bg.add_color_stop_rgb(1.0, 0.29, 0.19, 0.14);
    let _ = cr.set_source(&bg);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Warm cafe bokeh lights
    for &(bx, by, br, a) in &[
        (0.18, 0.22, 54.0, 0.16),
        (0.42, 0.14, 42.0, 0.12),
        (0.78, 0.20, 68.0, 0.18),
        (0.86, 0.42, 36.0, 0.12),
    ] {
        cr.set_source_rgba(1.0, 0.76, 0.42, a);
        cr.arc(w * bx, h * by, br, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    // Walnut table
    cr.set_source_rgb(0.22, 0.14, 0.10);
    cr.rectangle(0.0, h * 0.72, w, h * 0.28);
    let _ = cr.fill();

    // Ceramic latte cup (center-left)
    cr.set_source_rgb(0.94, 0.91, 0.86);
    cr.arc(w * 0.42, h * 0.62, 74.0, 0.0, PI);
    cr.close_path();
    let _ = cr.fill();
    cr.rectangle(w * 0.42 - 74.0, h * 0.52, 148.0, h * 0.10);
    let _ = cr.fill();
    // Espresso crema + latte art heart
    cr.set_source_rgb(0.49, 0.30, 0.17);
    cr.save().ok();
    cr.translate(w * 0.42, h * 0.52);
    cr.scale(1.0, 0.28);
    cr.arc(0.0, 0.0, 70.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
    cr.set_source_rgb(0.95, 0.90, 0.82);
    cr.arc(-14.0, -4.0, 18.0, 0.0, 2.0 * PI);
    cr.arc(14.0, -4.0, 18.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
    cr.restore().ok();

    // Glass Chemex carafe (right)
    cr.set_source_rgba(0.95, 0.97, 1.0, 0.22);
    cr.move_to(w * 0.67, h * 0.32);
    cr.line_to(w * 0.79, h * 0.32);
    cr.line_to(w * 0.75, h * 0.48);
    cr.line_to(w * 0.84, h * 0.76);
    cr.line_to(w * 0.62, h * 0.76);
    cr.line_to(w * 0.71, h * 0.48);
    cr.close_path();
    let _ = cr.fill();

    cr.set_source_rgba(0.36, 0.16, 0.08, 0.90);
    cr.move_to(w * 0.66, h * 0.58);
    cr.line_to(w * 0.80, h * 0.58);
    cr.line_to(w * 0.835, h * 0.755);
    cr.line_to(w * 0.625, h * 0.755);
    cr.close_path();
    let _ = cr.fill();
}

fn draw_arctic_aurora(cr: &cairo::Context, w: f64, h: f64) {
    let night = cairo::LinearGradient::new(0.0, 0.0, 0.0, h * 0.7);
    night.add_color_stop_rgb(0.0, 0.03, 0.05, 0.12);
    night.add_color_stop_rgb(1.0, 0.06, 0.15, 0.24);
    let _ = cr.set_source(&night);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Sweeping aurora curtains
    let aurora = cairo::LinearGradient::new(0.0, h * 0.10, w, h * 0.48);
    aurora.add_color_stop_rgba(0.0, 0.12, 0.92, 0.62, 0.55);
    aurora.add_color_stop_rgba(0.5, 0.22, 0.78, 0.88, 0.48);
    aurora.add_color_stop_rgba(1.0, 0.58, 0.32, 0.94, 0.40);
    let _ = cr.set_source(&aurora);
    cr.move_to(0.0, h * 0.38);
    cr.curve_to(w * 0.25, h * 0.12, w * 0.52, h * 0.44, w, h * 0.16);
    cr.line_to(w, h * 0.36);
    cr.curve_to(w * 0.58, h * 0.58, w * 0.28, h * 0.26, 0.0, h * 0.52);
    cr.close_path();
    let _ = cr.fill();

    // Snow peaks
    cr.set_source_rgb(0.07, 0.11, 0.18);
    cr.move_to(0.0, h * 0.72);
    cr.line_to(w * 0.22, h * 0.46);
    cr.line_to(w * 0.44, h * 0.62);
    cr.line_to(w * 0.70, h * 0.40);
    cr.line_to(w, h * 0.64);
    cr.line_to(w, h * 0.72);
    cr.close_path();
    let _ = cr.fill();

    // Fjord water + cabin glow
    cr.set_source_rgb(0.04, 0.09, 0.16);
    cr.rectangle(0.0, h * 0.72, w, h * 0.28);
    let _ = cr.fill();
    cr.set_source_rgb(0.98, 0.78, 0.36);
    cr.rectangle(w * 0.34, h * 0.67, 14.0, 12.0);
    let _ = cr.fill();
    cr.set_source_rgba(0.98, 0.78, 0.36, 0.35);
    cr.rectangle(w * 0.335, h * 0.74, 16.0, 38.0);
    let _ = cr.fill();
}

fn draw_portrait_avatar(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    bg1: (f64, f64, f64),
    bg2: (f64, f64, f64),
    skin: (f64, f64, f64),
    hair: (f64, f64, f64),
) {
    let grad = cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, bg1.0, bg1.1, bg1.2);
    grad.add_color_stop_rgb(1.0, bg2.0, bg2.1, bg2.2);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Subtle soft highlight circle
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
    cr.arc(w * 0.30, h * 0.25, w * 0.34, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Shoulders
    cr.set_source_rgba(0.10, 0.12, 0.18, 0.88);
    cr.arc(w * 0.50, h * 1.04, w * 0.36, PI, 2.0 * PI);
    let _ = cr.fill();

    // Neck + face
    cr.set_source_rgb(skin.0, skin.1, skin.2);
    cr.rectangle(w * 0.43, h * 0.60, w * 0.14, h * 0.14);
    let _ = cr.fill();
    cr.arc(w * 0.50, h * 0.44, w * 0.20, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Stylized hair crown
    cr.set_source_rgb(hair.0, hair.1, hair.2);
    cr.arc(w * 0.50, h * 0.38, w * 0.21, PI * 0.96, PI * 2.04);
    let _ = cr.fill();
}

fn draw_design_group_avatar(cr: &cairo::Context, w: f64, h: f64) {
    let grad = cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, 0.20, 0.44, 0.94);
    grad.add_color_stop_rgb(1.0, 0.48, 0.26, 0.88);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Geometric design grid emblem
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
    cr.set_line_width(7.0);
    cr.arc(w * 0.5, h * 0.5, w * 0.24, 0.0, 2.0 * PI);
    let _ = cr.stroke();
    fill_rounded_rect(cr, w * 0.38, h * 0.38, w * 0.24, h * 0.24, 8.0, (1.0, 1.0, 1.0, 0.92));
}

fn draw_bot_avatar(cr: &cairo::Context, w: f64, h: f64) {
    let grad = cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, 0.95, 0.45, 0.26);
    grad.add_color_stop_rgb(1.0, 0.86, 0.24, 0.46);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Compass paper-plane emblem
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.move_to(w * 0.24, h * 0.52);
    cr.line_to(w * 0.76, h * 0.28);
    cr.line_to(w * 0.62, h * 0.76);
    cr.line_to(w * 0.48, h * 0.58);
    cr.close_path();
    let _ = cr.fill();
}

fn draw_gnome_channel_avatar(cr: &cairo::Context, w: f64, h: f64) {
    let grad = cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, 0.12, 0.52, 0.88);
    grad.add_color_stop_rgb(1.0, 0.10, 0.72, 0.62);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    // Stylized 4-petal Adwaita/GNOME spark
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
    for &(dx, dy, r) in &[
        (-0.15, -0.18, 0.08),
        (0.0, -0.23, 0.075),
        (0.14, -0.17, 0.07),
        (0.0, 0.08, 0.19),
    ] {
        cr.arc(w * (0.5 + dx), h * (0.5 + dy), w * r, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }
}

fn draw_rust_channel_avatar(cr: &cairo::Context, w: f64, h: f64) {
    let grad = cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, 0.82, 0.34, 0.14);
    grad.add_color_stop_rgb(1.0, 0.54, 0.18, 0.12);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    cr.set_source_rgba(1.0, 0.96, 0.90, 0.94);
    cr.set_line_width(10.0);
    cr.arc(w * 0.5, h * 0.5, w * 0.23, 0.0, 2.0 * PI);
    let _ = cr.stroke();
    cr.arc(w * 0.5, h * 0.5, w * 0.08, 0.0, 2.0 * PI);
    let _ = cr.fill();
}

fn draw_cloud(cr: &cairo::Context, cx: f64, cy: f64, width: f64, height: f64) {
    cr.arc(cx - width * 0.25, cy, height * 0.55, 0.0, 2.0 * PI);
    cr.arc(cx, cy - height * 0.22, height * 0.72, 0.0, 2.0 * PI);
    cr.arc(cx + width * 0.26, cy + height * 0.05, height * 0.50, 0.0, 2.0 * PI);
    let _ = cr.fill();
}

fn draw_pine(cr: &cairo::Context, cx: f64, base_y: f64, height: f64) {
    let tiers = 3;
    for i in 0..tiers {
        let t = i as f64 / tiers as f64;
        let ty = base_y - height * (0.35 + t * 0.65);
        let by = base_y - height * (t * 0.45);
        let hw = height * (0.26 - t * 0.06);
        cr.move_to(cx, ty);
        cr.line_to(cx - hw, by);
        cr.line_to(cx + hw, by);
        cr.close_path();
        let _ = cr.fill();
    }
}

fn fill_rounded_rect(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: f64,
    rgba: (f64, f64, f64, f64),
) {
    let r = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    let _ = cr.fill();
}

// =============================================================================
// Local ephemeral HTTP server for the real WebKitGTK 6.0 `WebAppWindow`
// =============================================================================

pub(super) struct LocalMiniAppServer {
    pub(super) url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LocalMiniAppServer {
    pub(super) fn start() -> anyhow::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();

        let handle = thread::Builder::new()
            .name("showcase-webapp-http".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut reader = BufReader::new(match stream.try_clone() {
                                Ok(s) => s,
                                Err(_) => continue,
                            });
                            let mut line = String::new();
                            let _ = reader.read_line(&mut line);
                            let body = MINI_APP_HTML.as_bytes();
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(body);
                            let _ = stream.flush();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(15));
                        }
                        Err(_) => break,
                    }
                }
            })?;

        Ok(Self {
            url: format!("http://127.0.0.1:{port}/brew-roast"),
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for LocalMiniAppServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Realistic consumer Telegram Mini App page ("Brew & Roast — Specialty Coffee")
/// exercising the real `window.TelegramWebviewProxy` JS Bridge and live Adwaita theme sync.
const MINI_APP_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Brew &amp; Roast</title>
<style>
  :root {
    --bg: #242424;
    --sec-bg: #303030;
    --text: #ffffff;
    --hint: #9a9996;
    --accent: #78aeed;
    --btn: #3584e4;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0; padding: 16px;
    background: var(--bg); color: var(--text);
    font-family: Cantarell, Inter, system-ui, sans-serif;
    -webkit-font-smoothing: antialiased;
  }
  .banner {
    background: linear-gradient(135deg, #5c3317 0%, #9b5a2e 55%, #c58447 100%);
    border-radius: 16px; padding: 18px 18px 16px; margin-bottom: 14px;
    box-shadow: 0 8px 20px rgba(0,0,0,0.28);
  }
  .badge {
    display: inline-block; padding: 3px 9px; border-radius: 999px;
    background: rgba(255,255,255,0.20); color: #fff;
    font-size: 11px; font-weight: 700; letter-spacing: 0.03em;
  }
  .banner h1 { margin: 8px 0 4px; font-size: 20px; color: #fff; }
  .banner p { margin: 0; font-size: 13px; color: rgba(255,255,255,0.88); }
  .section-title {
    font-size: 12px; font-weight: 700; text-transform: uppercase;
    letter-spacing: 0.05em; color: var(--hint); margin: 14px 4px 8px;
  }
  .card {
    background: var(--sec-bg); border-radius: 14px; padding: 12px 14px;
    margin-bottom: 10px; border: 1px solid rgba(255,255,255,0.06);
  }
  .item {
    display: flex; align-items: center; justify-content: space-between;
    padding: 8px 0; border-bottom: 1px solid rgba(255,255,255,0.06);
  }
  .item:last-child { border-bottom: none; padding-bottom: 2px; }
  .item:first-child { padding-top: 2px; }
  .item-info { display: flex; align-items: center; gap: 11px; }
  .thumb {
    width: 40px; height: 40px; border-radius: 10px;
    display: flex; align-items: center; justify-content: center;
    font-size: 20px; background: rgba(255,255,255,0.07);
  }
  .name { font-size: 14px; font-weight: 600; }
  .sub { font-size: 12px; color: var(--hint); margin-top: 2px; }
  .price { font-size: 14px; font-weight: 700; color: var(--accent); }
  .chips { display: flex; gap: 8px; margin-top: 8px; }
  .chip {
    padding: 6px 12px; border-radius: 999px; font-size: 12px; font-weight: 600;
    background: rgba(255,255,255,0.07); color: var(--text);
  }
  .chip.active { background: var(--btn); color: #fff; }
  .summary-row {
    display: flex; justify-content: space-between; font-size: 13px; padding: 4px 0;
  }
  .summary-row.total { font-size: 15px; font-weight: 700; padding-top: 8px; margin-top: 4px; border-top: 1px solid rgba(255,255,255,0.08); }
</style>
</head>
<body>
  <div class="banner">
    <span class="badge">ROASTERY PICKUP • 10 MIN</span>
    <h1>Brew &amp; Roast</h1>
    <p>Single-origin pour-overs &amp; fresh pastry • Valencia St</p>
  </div>

  <div class="section-title">Your Order</div>
  <div class="card">
    <div class="item">
      <div class="item-info">
        <div class="thumb">☕</div>
        <div>
          <div class="name">Ethiopia Yirgacheffe V60</div>
          <div class="sub">Medium 300 ml • Floral &amp; bergamot</div>
        </div>
      </div>
      <div class="price">$6.50</div>
    </div>
    <div class="item">
      <div class="item-info">
        <div class="thumb">🥐</div>
        <div>
          <div class="name">Toasted Almond Croissant</div>
          <div class="sub">Warmed • Baked 07:30</div>
        </div>
      </div>
      <div class="price">$5.25</div>
    </div>
    <div class="item">
      <div class="item-info">
        <div class="thumb">🧊</div>
        <div>
          <div class="name">Iced Oat Flat White</div>
          <div class="sub">Double ristretto • Oatly Barista</div>
        </div>
      </div>
      <div class="price">$5.75</div>
    </div>
  </div>

  <div class="section-title">Pickup Window</div>
  <div class="card">
    <div class="sub">Valencia St Counter — Ready at 15:40</div>
    <div class="chips">
      <div class="chip active">ASAP (10 min)</div>
      <div class="chip">16:00</div>
      <div class="chip">16:30</div>
    </div>
  </div>

  <div class="card">
    <div class="summary-row"><span>Subtotal (3 items)</span><span>$17.50</span></div>
    <div class="summary-row"><span>Member Reward</span><span style="color:#4ade80">−$3.00</span></div>
    <div class="summary-row total"><span>Total</span><span>$14.50</span></div>
  </div>

  <script>
    function applyTheme(p) {
      if (!p) return;
      const r = document.documentElement.style;
      if (p.bg_color) r.setProperty('--bg', p.bg_color);
      if (p.secondary_bg_color) r.setProperty('--sec-bg', p.secondary_bg_color);
      if (p.text_color) r.setProperty('--text', p.text_color);
      if (p.hint_color) r.setProperty('--hint', p.hint_color);
      if (p.accent_text_color) r.setProperty('--accent', p.accent_text_color);
      if (p.button_color) r.setProperty('--btn', p.button_color);
    }
    window.Telegram = window.Telegram || {};
    window.Telegram.WebView = window.Telegram.WebView || {
      receiveEvent: function(eventType, eventData) {
        if (eventType === 'theme_changed' && eventData && eventData.theme_params) {
          applyTheme(eventData.theme_params);
        }
      }
    };
    if (window.TelegramWebviewProxy) {
      const post = (t, d) => window.TelegramWebviewProxy.postEvent(t, JSON.stringify(d));
      post('web_app_ready', {});
      post('web_app_request_theme', {});
      post('web_app_setup_back_button', { is_visible: true });
      post('web_app_setup_main_button', {
        is_visible: true,
        is_active: true,
        text: 'Order & Pay • $14.50'
      });
      post('web_app_setup_secondary_button', {
        is_visible: true,
        is_active: true,
        text: 'Pickup 10m',
        position: 'left'
      });
    }
  </script>
</body>
</html>
"#;
