use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;

use crate::config;

const GRADIENT_TEX_SIZE: usize = 128;

const GRADIENT_POSITIONS: [(f32, f32); 4] =
    [(0.80, 0.10), (0.35, 0.25), (0.20, 0.90), (0.65, 0.75)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BackgroundStyle {
    #[default]
    Default,
    Gradient,
    Plain,
}

impl BackgroundStyle {
    fn from_setting(value: &str) -> Self {
        match value {
            "gradient" => Self::Gradient,
            "plain" => Self::Plain,
            _ => Self::Default,
        }
    }
}

thread_local! {
    static BACKGROUND_INSTANCES: RefCell<Vec<glib::WeakRef<Background>>> = const { RefCell::new(Vec::new()) };
    static CUSTOM_BACKGROUND: RefCell<Option<tdlib::types::Background>> = const { RefCell::new(None) };
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Background {
        /// Small CPU-rendered 128x128 smooth 4-point gradient texture (regenerated only on theme change).
        pub(super) gradient_texture: RefCell<Option<gdk::Texture>>,
        /// Single pre-composited (gradient + doodle pattern) texture cached for the current widget size.
        pub(super) baked_texture: RefCell<Option<gdk::Texture>>,
        pub(super) last_size: Cell<(i32, i32)>,
        pub(super) rebake_timer: RefCell<Option<glib::SourceId>>,
        pub(super) pattern: OnceCell<gdk::Texture>,
        pub(super) dark: Cell<bool>,
        pub(super) colors: RefCell<[[f32; 3]; 4]>,
        pub(super) style: Cell<BackgroundStyle>,
        pub(super) settings: OnceCell<gio::Settings>,
        pub(super) dark_notify_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) high_contrast_notify_id: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Background {
        const NAME: &'static str = "PaplContentBackground";
        type Type = super::Background;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for Background {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let pattern = gdk::Texture::from_resource("/io/github/mrcook1e/TelegramAdwaita/images/pattern.svg");
            let _ = self.pattern.set(pattern);

            BACKGROUND_INSTANCES.with(|instances| {
                let mut list = instances.borrow_mut();
                list.retain(|w| w.upgrade().is_some());
                list.push(obj.downgrade());
            });

            let settings = gio::Settings::new(config::APP_ID);
            self.style.set(BackgroundStyle::from_setting(
                &settings.string("chat-background-style"),
            ));
            settings.connect_changed(
                Some("chat-background-style"),
                clone!(
                    #[weak]
                    obj,
                    move |settings, _| {
                        let imp = obj.imp();
                        imp.style.set(BackgroundStyle::from_setting(
                            &settings.string("chat-background-style"),
                        ));
                        imp.baked_texture.take();
                        imp.last_size.set((0, 0));
                        if let Some(id) = imp.rebake_timer.take() {
                            id.remove();
                        }
                        obj.queue_draw();
                    }
                ),
            );
            let _ = self.settings.set(settings);

            let style_manager = adw::StyleManager::default();
            obj.apply_theme_for_dark(style_manager.is_dark());

            let dark_id = style_manager.connect_dark_notify(clone!(
                #[weak]
                obj,
                move |style_manager| {
                    obj.apply_theme_for_dark(style_manager.is_dark());
                }
            ));
            self.dark_notify_id.replace(Some(dark_id));

            if style_manager.is_high_contrast() {
                obj.add_css_class("fallback");
            }

            let high_contrast_id = style_manager.connect_high_contrast_notify(clone!(
                #[weak]
                obj,
                move |style_manager| {
                    if style_manager.is_high_contrast() {
                        obj.add_css_class("fallback");
                    } else {
                        obj.remove_css_class("fallback");
                    }
                    obj.queue_draw();
                }
            ));
            self.high_contrast_notify_id.replace(Some(high_contrast_id));
        }

        fn dispose(&self) {
            if let Some(id) = self.rebake_timer.take() {
                id.remove();
            }
            let style_manager = adw::StyleManager::default();
            if let Some(id) = self.dark_notify_id.take() {
                style_manager.disconnect(id);
            }
            if let Some(id) = self.high_contrast_notify_id.take() {
                style_manager.disconnect(id);
            }
        }
    }

    impl WidgetImpl for Background {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let style = self.style.get();

            if widget.has_css_class("fallback") || style == BackgroundStyle::Plain {
                if let Some(child) = widget.child() {
                    widget.snapshot_child(&child, snapshot);
                }
                return;
            }

            let width = widget.width();
            let height = widget.height();

            if width <= 0 || height <= 0 {
                return;
            }

            let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);

            if style == BackgroundStyle::Gradient {
                if let Some(gradient) = self.ensure_gradient_texture() {
                    snapshot.append_texture(&gradient, &bounds);
                }
                if let Some(child) = widget.child() {
                    widget.snapshot_child(&child, snapshot);
                }
                return;
            }

            let size_changed = self.last_size.get() != (width, height);

            if self.baked_texture.borrow().is_none() {
                if let Some(id) = self.rebake_timer.take() {
                    id.remove();
                }
                let baked = self.bake_background_texture(&bounds);
                self.baked_texture.replace(baked);
                self.last_size.set((width, height));
            } else if size_changed {
                self.schedule_rebake();
            }

            if let Some(texture) = self.baked_texture.borrow().as_ref() {
                snapshot.append_texture(texture, &bounds);
            } else if let Some(gradient) = self.ensure_gradient_texture() {
                snapshot.append_texture(&gradient, &bounds);
            }

            if let Some(child) = widget.child() {
                widget.snapshot_child(&child, snapshot);
            }
        }
    }

    impl BinImpl for Background {}

    impl Background {
        fn schedule_rebake(&self) {
            if let Some(id) = self.rebake_timer.take() {
                id.remove();
            }

            let obj = self.obj();
            let source_id = glib::timeout_add_local_once(
                std::time::Duration::from_millis(120),
                clone!(
                    #[weak]
                    obj,
                    move || {
                        let imp = obj.imp();
                        imp.rebake_timer.take();
                        if obj.has_css_class("fallback")
                            || imp.style.get() != BackgroundStyle::Default
                        {
                            return;
                        }
                        let width = obj.width();
                        let height = obj.height();
                        if width <= 0 || height <= 0 {
                            return;
                        }
                        if imp.last_size.get() == (width, height)
                            && imp.baked_texture.borrow().is_some()
                        {
                            return;
                        }
                        let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                        let baked = imp.bake_background_texture(&bounds);
                        imp.baked_texture.replace(baked);
                        imp.last_size.set((width, height));
                        obj.queue_draw();
                    }
                ),
            );
            self.rebake_timer.replace(Some(source_id));
        }

        fn ensure_gradient_texture(&self) -> Option<gdk::Texture> {
            if let Some(tex) = self.gradient_texture.borrow().as_ref() {
                return Some(tex.clone());
            }

            let colors = *self.colors.borrow();
            let tex = render_freeform_gradient_texture(colors);
            self.gradient_texture.replace(Some(tex.clone()));
            Some(tex)
        }

        fn bake_background_texture(&self, bounds: &graphene::Rect) -> Option<gdk::Texture> {
            let renderer = self.obj().native()?.renderer()?;
            let gradient = self.ensure_gradient_texture()?;

            let sub = gtk::Snapshot::new();
            sub.append_texture(&gradient, bounds);

            if let Some(pattern) = self.pattern.get() {
                let pattern_bounds = graphene::Rect::new(
                    0.0,
                    0.0,
                    pattern.width() as f32 * 0.3,
                    pattern.height() as f32 * 0.3,
                );

                let mut matrix = [0.0f32; 16];
                let mut offset = [0.0f32; 4];
                if self.dark.get() {
                    matrix[15] = -0.3;
                    offset = [0.08, 0.08, 0.08, 1.0];
                } else {
                    matrix[15] = 0.1;
                }
                let color_matrix = graphene::Matrix::from_float(matrix);
                let color_offset = graphene::Vec4::from_float(offset);

                sub.push_color_matrix(&color_matrix, &color_offset);
                sub.push_repeat(bounds, Some(&pattern_bounds));
                sub.append_texture(pattern, &pattern_bounds);
                sub.pop();
                sub.pop();
            }

            let node = sub.to_node()?;
            Some(renderer.render_texture(&node, Some(bounds)))
        }
    }
}

glib::wrapper! {
    pub(crate) struct Background(ObjectSubclass<imp::Background>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Background {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_theme(&self, theme: tdlib::types::ThemeSettings) {
        let Some(background) = theme.background else {
            return;
        };
        self.set_background(&background);
    }

    pub(crate) fn set_background(&self, background: &tdlib::types::Background) {
        let imp = self.imp();

        imp.dark.set(background.is_dark);

        let colors = match &background.r#type {
            tdlib::enums::BackgroundType::Pattern(pattern) => {
                colors_from_fill(&pattern.fill, background.is_dark)
            }
            tdlib::enums::BackgroundType::Fill(fill) => {
                colors_from_fill(&fill.fill, background.is_dark)
            }
            tdlib::enums::BackgroundType::Wallpaper(_)
            | tdlib::enums::BackgroundType::ChatTheme(_) => default_colors(background.is_dark),
        };

        imp.colors.replace(colors);
        imp.gradient_texture.take();
        imp.baked_texture.take();
        imp.last_size.set((0, 0));
        if let Some(id) = imp.rebake_timer.take() {
            id.remove();
        }
        self.queue_draw();
    }

    pub(crate) fn apply_custom_background(background: &tdlib::types::Background) {
        CUSTOM_BACKGROUND.with(|slot| {
            *slot.borrow_mut() = Some(background.clone());
        });
        BACKGROUND_INSTANCES.with(|instances| {
            let mut list = instances.borrow_mut();
            list.retain(|weak| {
                if let Some(bg) = weak.upgrade() {
                    bg.set_background(background);
                    true
                } else {
                    false
                }
            });
        });
    }

    fn apply_theme_for_dark(&self, is_dark: bool) {
        let custom = CUSTOM_BACKGROUND.with(|slot| slot.borrow().clone());
        if let Some(bg) = custom.filter(|bg| bg.is_dark == is_dark) {
            self.set_background(&bg);
        } else {
            self.set_theme(hard_coded_themes(is_dark));
        }
    }
}

impl Default for Background {
    fn default() -> Self {
        Self::new()
    }
}

fn unpack_rgb(int_color: i32) -> [f32; 3] {
    let r = ((int_color >> 16) & 0xFF) as f32 / 255.0;
    let g = ((int_color >> 8) & 0xFF) as f32 / 255.0;
    let b = (int_color & 0xFF) as f32 / 255.0;
    [r, g, b]
}

fn default_colors(dark: bool) -> [[f32; 3]; 4] {
    let hex = if dark {
        [0xd6932e, 0xbc40db, 0x4280d7, 0x614ed5]
    } else {
        [0x94dae9, 0x9aeddb, 0x94c3f6, 0xac96f7]
    };
    hex.map(unpack_rgb)
}

fn colors_from_fill(fill: &tdlib::enums::BackgroundFill, dark: bool) -> [[f32; 3]; 4] {
    match fill {
        tdlib::enums::BackgroundFill::Solid(solid) => {
            let c = unpack_rgb(solid.color);
            [c, c, c, c]
        }
        tdlib::enums::BackgroundFill::Gradient(grad) => {
            let top = unpack_rgb(grad.top_color);
            let bottom = unpack_rgb(grad.bottom_color);
            [top, top, bottom, bottom]
        }
        tdlib::enums::BackgroundFill::FreeformGradient(grad) => {
            if grad.colors.is_empty() {
                default_colors(dark)
            } else {
                let mut out = [[0.0f32; 3]; 4];
                for (i, slot) in out.iter_mut().enumerate() {
                    let color = grad.colors[i.min(grad.colors.len() - 1)];
                    *slot = unpack_rgb(color);
                }
                out
            }
        }
    }
}

/// Renders Telegram's 4-point freeform gradient onto a compact 128x128 RGBA texture.
/// GPU bilinear upscaling produces an identical smooth gradient at virtually zero cost.
fn render_freeform_gradient_texture(colors: [[f32; 3]; 4]) -> gdk::Texture {
    let size = GRADIENT_TEX_SIZE;
    let mut pixels = vec![0u8; size * size * 4];
    let inv = 1.0 / (size - 1) as f32;

    for y in 0..size {
        let uv_y = 1.0 - (y as f32 * inv);
        let row_offset = y * size * 4;
        for x in 0..size {
            let uv_x = x as f32 * inv;

            let mut d = [0.0f32; 4];
            let mut min_d = f32::MAX;
            for i in 0..4 {
                let dx = uv_x - GRADIENT_POSITIONS[i].0;
                let dy = uv_y - GRADIENT_POSITIONS[i].1;
                let dist = (dx * dx + dy * dy).sqrt();
                d[i] = dist;
                if dist < min_d {
                    min_d = dist;
                }
            }

            let mut sum_w = 0.0f32;
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;

            for i in 0..4 {
                let t = (1.0 - (d[i] - min_d)).max(0.0);
                let t2 = t * t;
                let w = t2 * t2 * t; // t^5
                sum_w += w;
                r += colors[i][0] * w;
                g += colors[i][1] * w;
                b += colors[i][2] * w;
            }

            let inv_sum = if sum_w > 0.0 { 1.0 / sum_w } else { 0.0 };
            let idx = row_offset + x * 4;
            pixels[idx] = ((r * inv_sum).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 1] = ((g * inv_sum).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 2] = ((b * inv_sum).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }

    let bytes = glib::Bytes::from_owned(pixels);
    gdk::MemoryTexture::new(
        size as i32,
        size as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        size * 4,
    )
    .upcast()
}

fn hard_coded_themes(dark: bool) -> tdlib::types::ThemeSettings {
    fn theme(dark: bool, colors: Vec<i32>) -> tdlib::types::ThemeSettings {
        use tdlib::enums::BackgroundFill::*;
        use tdlib::enums::BackgroundType::Fill;
        use tdlib::enums::BuiltInTheme;
        use tdlib::types::*;

        ThemeSettings {
            base_theme: if dark {
                BuiltInTheme::Night
            } else {
                BuiltInTheme::Day
            },
            background: Some(Background {
                is_default: true,
                is_dark: dark,
                r#type: Fill(BackgroundTypeFill {
                    fill: FreeformGradient(BackgroundFillFreeformGradient { colors }),
                }),
                id: 0,
                name: String::new(),
                document: None,
            }),
            accent_color: 0,
            animate_outgoing_message_fill: false,
            outgoing_message_accent_color: 0,
            outgoing_message_fill: Some(Solid(BackgroundFillSolid { color: 0 })),
        }
    }

    if dark {
        theme(dark, vec![0xd6932e, 0xbc40db, 0x4280d7, 0x614ed5])
    } else {
        theme(dark, vec![0x94dae9, 0x9aeddb, 0x94c3f6, 0xac96f7])
    }
}
