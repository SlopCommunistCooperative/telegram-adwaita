use std::cell::{Cell, OnceCell, RefCell};

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use super::EmojiStickerPicker;
use crate::model;
use crate::services::texture_cache;
use crate::ui::components::custom_emoji::CustomEmojiIcon;
use crate::utils;

mod emoji_cell_imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct EmojiGridCell {
        pub(super) icon: OnceCell<CustomEmojiIcon>,
        pub(super) label: OnceCell<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmojiGridCell {
        const NAME: &'static str = "PaplEmojiGridCell";
        type Type = super::EmojiGridCell;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for EmojiGridCell {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.set_width_request(38);
            obj.set_height_request(38);
            obj.set_halign(gtk::Align::Center);
            obj.set_valign(gtk::Align::Center);

            let container = gtk::Box::builder()
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();

            let icon = CustomEmojiIcon::with_size(28);
            icon.set_halign(gtk::Align::Center);
            icon.set_valign(gtk::Align::Center);
            icon.set_hexpand(true);
            icon.set_vexpand(true);
            icon.set_visible(false);

            let label = gtk::Label::new(None);
            let attrs = gtk::pango::AttrList::new();
            attrs.insert(gtk::pango::AttrSize::new_size_absolute(20 * gtk::pango::SCALE));
            label.set_attributes(Some(&attrs));
            label.set_halign(gtk::Align::Center);
            label.set_valign(gtk::Align::Center);
            label.set_hexpand(true);
            label.set_vexpand(true);
            label.set_visible(false);

            container.append(&icon);
            container.append(&label);
            obj.set_child(Some(&container));

            let _ = self.icon.set(icon);
            let _ = self.label.set(label);
        }

        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for EmojiGridCell {}
    impl BinImpl for EmojiGridCell {}
}

glib::wrapper! {
    /// Safe recycled cell widget for the emoji picker `GtkGridView`.
    pub(super) struct EmojiGridCell(ObjectSubclass<emoji_cell_imp::EmojiGridCell>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EmojiGridCell {
    pub(super) fn new() -> Self {
        glib::Object::new()
    }

    pub(super) fn bind_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        if let Some(label) = imp.label.get() {
            label.set_visible(false);
            label.set_text("");
        }
        if !sticker.emoji.is_empty() {
            self.set_tooltip_text(Some(&sticker.emoji));
        } else {
            self.set_tooltip_text(None);
        }
        if let Some(icon) = imp.icon.get() {
            icon.set_visible(true);
            icon.set_sticker(sticker, session);
        }
    }

    pub(super) fn bind_standard(&self, emoji: &str) {
        let imp = self.imp();
        if let Some(icon) = imp.icon.get() {
            icon.set_visible(false);
            icon.clear();
        }
        if let Some(label) = imp.label.get() {
            label.set_text(emoji);
            label.set_visible(true);
        }
        self.set_tooltip_text(Some(emoji));
    }

    pub(super) fn unbind(&self) {
        let imp = self.imp();
        if let Some(icon) = imp.icon.get() {
            icon.set_visible(false);
            icon.clear();
        }
        if let Some(label) = imp.label.get() {
            label.set_visible(false);
            label.set_text("");
        }
        self.set_tooltip_text(None);
    }
}

mod gif_cell_imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct GifGridCell {
        pub(super) picture: OnceCell<gtk::Picture>,
        pub(super) bound_anim: RefCell<Option<tdlib::types::Animation>>,
        pub(super) static_tex: RefCell<Option<gdk::Texture>>,
        pub(super) cell_gen: Cell<u64>,
        pub(super) picker: glib::WeakRef<EmojiStickerPicker>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GifGridCell {
        const NAME: &'static str = "PaplGifGridCell";
        type Type = super::GifGridCell;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for GifGridCell {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.set_halign(gtk::Align::Center);
            obj.set_valign(gtk::Align::Center);

            let picture = gtk::Picture::builder()
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Cover)
                .width_request(104)
                .height_request(84)
                .build();

            let frame = gtk::Box::builder()
                .overflow(gtk::Overflow::Hidden)
                .css_classes(["card"])
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();
            frame.append(&picture);

            let motion = gtk::EventControllerMotion::new();
            motion.connect_enter(clone!(
                #[weak(rename_to = cell)]
                obj,
                move |_, _, _| {
                    cell.on_hover_enter();
                }
            ));
            motion.connect_leave(clone!(
                #[weak(rename_to = cell)]
                obj,
                move |_| {
                    if let Some(picker) = cell.imp().picker.upgrade() {
                        picker.clear_active_gif_preview();
                    }
                }
            ));
            frame.add_controller(motion);

            obj.set_child(Some(&frame));
            let _ = self.picture.set(picture);
        }

        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for GifGridCell {}
    impl BinImpl for GifGridCell {}
}

glib::wrapper! {
    /// Safe recycled cell widget for the GIF picker `GtkGridView`.
    pub(super) struct GifGridCell(ObjectSubclass<gif_cell_imp::GifGridCell>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GifGridCell {
    pub(super) fn new(picker: &EmojiStickerPicker) -> Self {
        let cell: Self = glib::Object::new();
        cell.imp().picker.set(Some(picker));
        cell
    }

    fn on_hover_enter(&self) {
        let Some(picker) = self.imp().picker.upgrade() else {
            return;
        };
        if !crate::application::autoplay_animations() || !picker.is_mapped() {
            return;
        }
        let Some(anim) = self.imp().bound_anim.borrow().clone() else {
            return;
        };
        let Some(session) = picker.imp().session.upgrade() else {
            return;
        };

        picker.clear_active_gif_preview();
        let hover_gen = picker.imp().gif_hover_gen.get();

        if anim.animation.local.is_downloading_completed && !anim.animation.local.path.is_empty() {
            picker.start_gif_hover_preview(self, &anim.animation.local.path);
        } else {
            let anim_file_id = anim.animation.id;
            let (abort_handle, abort_reg) = futures::future::AbortHandle::new_pair();
            picker.imp().gif_hover_abort.replace(Some(abort_handle));
            utils::spawn(clone!(
                #[weak]
                picker,
                #[weak]
                session,
                #[weak(rename_to = cell)]
                self,
                async move {
                    let res = futures::future::Abortable::new(
                        session.download_file_with_priority(anim_file_id, 24),
                        abort_reg,
                    )
                    .await;
                    if let Ok(Ok(file)) = res {
                        if picker.imp().gif_hover_gen.get() == hover_gen
                            && picker.is_mapped()
                            && !file.local.path.is_empty()
                        {
                            picker.start_gif_hover_preview(&cell, &file.local.path);
                        }
                    }
                }
            ));
        }
    }

    pub(super) fn set_stream_paintable(&self, media: &crate::ui::PlayerStream) {
        if let Some(picture) = self.imp().picture.get() {
            picture.set_paintable(Some(media));
        }
    }

    pub(super) fn restore_static_paintable(&self) {
        if let Some(picture) = self.imp().picture.get() {
            let tex = self.imp().static_tex.borrow().clone();
            picture.set_paintable(tex.as_ref());
        }
    }

    pub(super) fn bind(&self, animation: tdlib::types::Animation, session: &model::ClientStateSession) {
        let imp = self.imp();
        let Some(picture) = imp.picture.get() else {
            return;
        };

        let gen = imp.cell_gen.get().wrapping_add(1);
        imp.cell_gen.set(gen);
        imp.bound_anim.replace(Some(animation.clone()));
        imp.static_tex.replace(None);

        if !animation.file_name.is_empty() {
            self.set_tooltip_text(Some(&animation.file_name));
        } else {
            self.set_tooltip_text(None);
        }

        if let Some(ref mini) = animation.minithumbnail {
            if let Some(tex) = texture_cache::get_cached_minithumbnail(&mini.data) {
                picture.set_paintable(Some(&tex));
                imp.static_tex.replace(Some(tex));
            } else {
                picture.set_paintable(gdk::Paintable::NONE);
                let mini_data = mini.data.clone();
                utils::spawn(clone!(
                    #[weak(rename_to = cell)]
                    self,
                    async move {
                        if let Some(tex) =
                            texture_cache::load_minithumbnail_async(mini_data).await
                        {
                            let imp = cell.imp();
                            if imp.cell_gen.get() == gen && imp.static_tex.borrow().is_none() {
                                imp.static_tex.replace(Some(tex.clone()));
                                if let Some(pic) = imp.picture.get() {
                                    if pic
                                        .paintable()
                                        .and_then(|p| p.downcast::<crate::ui::PlayerStream>().ok())
                                        .is_none()
                                    {
                                        pic.set_paintable(Some(&tex));
                                    }
                                }
                            }
                        }
                    }
                ));
            }
        } else {
            picture.set_paintable(gdk::Paintable::NONE);
        }

        if let Some(thumb) = animation.thumbnail {
            if matches!(
                thumb.format,
                tdlib::enums::ThumbnailFormat::Jpeg
                    | tdlib::enums::ThumbnailFormat::Webp
                    | tdlib::enums::ThumbnailFormat::Png
                    | tdlib::enums::ThumbnailFormat::Gif
            ) {
                if let Some(cached) = texture_cache::get_cached_file(thumb.file.id, 220) {
                    picture.set_paintable(Some(&cached));
                    imp.static_tex.replace(Some(cached));
                } else {
                    utils::spawn(clone!(
                        #[weak]
                        session,
                        #[weak(rename_to = cell)]
                        self,
                        async move {
                            let thumb_path = if thumb.file.local.is_downloading_completed
                                && !thumb.file.local.path.is_empty()
                            {
                                Some(thumb.file.local.path)
                            } else {
                                session
                                    .download_file_with_priority(thumb.file.id, 16)
                                    .await
                                    .ok()
                                    .map(|f| f.local.path)
                                    .filter(|p| !p.is_empty())
                            };
                            if cell.imp().cell_gen.get() != gen {
                                return;
                            }
                            if let Some(path) = thumb_path {
                                if let Some(tex) =
                                    texture_cache::load_file_texture(thumb.file.id, path, 220).await
                                {
                                    let imp = cell.imp();
                                    if imp.cell_gen.get() == gen {
                                        imp.static_tex.replace(Some(tex.clone()));
                                        if let Some(pic) = imp.picture.get() {
                                            if pic
                                                .paintable()
                                                .and_then(|p| {
                                                    p.downcast::<crate::ui::PlayerStream>().ok()
                                                })
                                                .is_none()
                                            {
                                                pic.set_paintable(Some(&tex));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    ));
                }
            }
        }
    }

    pub(super) fn unbind(&self) {
        let imp = self.imp();
        imp.cell_gen.set(imp.cell_gen.get().wrapping_add(1));
        imp.bound_anim.replace(None);
        imp.static_tex.replace(None);
        self.set_tooltip_text(None);

        if let Some(picture) = imp.picture.get() {
            let is_streaming = picture
                .paintable()
                .and_then(|p| p.downcast::<crate::ui::PlayerStream>().ok())
                .is_some();
            if is_streaming {
                if let Some(picker) = imp.picker.upgrade() {
                    picker.clear_active_gif_preview();
                }
            }
            picture.set_paintable(gdk::Paintable::NONE);
        }
    }
}
