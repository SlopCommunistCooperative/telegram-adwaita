use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use crate::model;
use crate::texture_cache;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::Sticker)]
    pub(crate) struct Sticker {
        pub(super) file_id: Cell<i32>,
        pub(super) load_generation: Cell<u64>,
        pub(super) aspect_ratio: Cell<f64>,
        pub(super) child: RefCell<Option<gtk::Widget>>,

        #[property(get, set = Self::set_longer_side_size)]
        pub(super) longer_side_size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sticker {
        const NAME: &'static str = "PaplSticker";
        type Type = super::Sticker;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Sticker {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            Self::derived_set_property(self, id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            Self::derived_property(self, id, pspec)
        }

        fn dispose(&self) {
            if let Some(child) = self.child.replace(None) {
                child.unparent()
            }
        }
    }

    impl WidgetImpl for Sticker {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = self.longer_side_size.get();
            let aspect_ratio = self.aspect_ratio.get().max(0.01);

            let min_size = 1;

            let size = if let gtk::Orientation::Horizontal = orientation {
                if aspect_ratio >= 1.0 {
                    size
                } else {
                    (size as f64 * aspect_ratio) as i32
                }
            } else if aspect_ratio >= 1.0 {
                (size as f64 / aspect_ratio) as i32
            } else {
                size
            }
            .max(min_size);

            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = &*self.child.borrow() {
                child.allocate(width, height, baseline, None);
            }
        }
    }

    impl Sticker {
        fn set_longer_side_size(&self, size: i32) {
            if self.longer_side_size.get() != size {
                self.longer_side_size.set(size);
                self.obj().queue_resize();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sticker(ObjectSubclass<imp::Sticker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sticker {
    fn target_max_size(&self) -> u32 {
        let base = self.imp().longer_side_size.get().max(176) as u32;
        base * (self.scale_factor().clamp(1, 3) as u32)
    }

    pub(crate) fn update_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        looped: bool,
        session: model::ClientStateSession,
    ) {
        let imp = self.imp();

        let file_id = sticker.sticker.id;
        if imp.file_id.replace(file_id) == file_id {
            return;
        }

        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let aspect_ratio = if sticker.height > 0 {
            sticker.width as f64 / sticker.height as f64
        } else {
            1.0
        };
        imp.aspect_ratio.set(aspect_ratio);

        let format = sticker.format;
        let max_size = self.target_max_size();

        if matches!(format, tdlib::enums::StickerFormat::Webp) {
            if let Some(texture) = texture_cache::get_cached_file(file_id, max_size) {
                self.set_picture_paintable(Some(&texture));
                return;
            }
        } else {
            self.show_placeholder();
            return;
        }

        self.set_picture_paintable(gdk::Paintable::NONE);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                if sticker.sticker.local.is_downloading_completed
                    && !sticker.sticker.local.path.is_empty()
                {
                    obj.load_sticker(
                        sticker.sticker.local.path,
                        file_id,
                        max_size,
                        gen,
                        looped,
                        format,
                    )
                    .await;
                } else {
                    obj.download_sticker(file_id, max_size, gen, &session, looped, format)
                        .await
                }
            }
        ));
    }

    pub(crate) fn play_animation(&self) {}

    async fn download_sticker(
        &self,
        file_id: i32,
        max_size: u32,
        gen: u64,
        session: &model::ClientStateSession,
        looped: bool,
        format: tdlib::enums::StickerFormat,
    ) {
        match session.download_file(file_id).await {
            Ok(file) => {
                if self.imp().load_generation.get() == gen {
                    self.load_sticker(file.local.path, file_id, max_size, gen, looped, format)
                        .await;
                }
            }
            Err(e) => {
                log::warn!("Failed to download a sticker: {e:?}");
            }
        }
    }

    async fn load_sticker(
        &self,
        path: String,
        file_id: i32,
        max_size: u32,
        gen: u64,
        _looped: bool,
        format: tdlib::enums::StickerFormat,
    ) {
        match format {
            tdlib::enums::StickerFormat::Webp => {
                if let Some(texture) =
                    texture_cache::load_file_texture(file_id, path, max_size).await
                {
                    if self.imp().load_generation.get() == gen {
                        self.set_picture_paintable(Some(&texture));
                    }
                }
            }
            _ => {
                if self.imp().load_generation.get() == gen {
                    self.show_placeholder();
                }
            }
        }
    }

    fn set_picture_paintable(&self, paintable: Option<&impl IsA<gdk::Paintable>>) {
        let imp = self.imp();
        let existing_picture = imp
            .child
            .borrow()
            .as_ref()
            .and_then(|w| w.downcast_ref::<gtk::Picture>().cloned());

        if let Some(picture) = existing_picture {
            picture.set_paintable(paintable);
        } else {
            let picture = gtk::Picture::new();
            picture.set_paintable(paintable);
            self.set_child(Some(picture.upcast()));
        }
    }

    fn show_placeholder(&self) {
        let image = gtk::Image::from_icon_name("face-smile-symbolic");
        image.add_css_class("dim-label");
        self.set_child(Some(image.upcast()));
    }

    fn set_child(&self, child: Option<gtk::Widget>) {
        let imp = self.imp();

        if let Some(ref child) = child {
            child.set_parent(self);
        }

        if let Some(old) = imp.child.replace(child) {
            old.unparent()
        }
    }
}
