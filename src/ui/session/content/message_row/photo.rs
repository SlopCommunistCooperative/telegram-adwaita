use std::cell::Cell;
use std::sync::OnceLock;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const PHOTO_BASE_MAX_SIZE: u32 = 480;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/photo.ui")]
    pub(crate) struct MessagePhoto {
        pub(super) scope: super::super::cell_scope::CellScope,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) displayed_max_size: Cell<u32>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) picture: TemplateChild<ui::MediaPicture>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessagePhoto {
        const NAME: &'static str = "PaplMessagePhoto";
        type Type = super::MessagePhoto;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessagePhoto {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.connect_scale_factor_notify(|obj| {
                if let Some(message) = obj.imp().message.upgrade() {
                    obj.update_photo(&message);
                }
            });

            let click = gtk::GestureClick::builder().button(1).build();
            click.connect_released(clone!(
                #[weak]
                obj,
                move |gesture, n_press, _, _| {
                    if n_press == 1 {
                        if let Some(message) = obj.imp().message.upgrade() {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            let parent = obj
                                .root()
                                .and_then(|r| r.downcast::<gtk::Window>().ok());
                            ui::MediaViewer::open_message(parent.as_ref(), &message);
                        }
                    }
                }
            ));
            self.picture.add_controller(click);
        }

        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for MessagePhoto {}
    impl ui::MessageBaseImpl for MessagePhoto {}
}

glib::wrapper! {
    pub(crate) struct MessagePhoto(ObjectSubclass<imp::MessagePhoto>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessagePhoto {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        imp.scope.unbind();
        imp.message.set(Some(message));
        imp.message_bubble.update_from_message(message, true);
        self.update_caption(message);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_caption(message);
                obj.update_photo(message);
            }
        ));
        imp.scope.track_signal(message, handler_id);
        self.update_photo(message);

        self.notify("message");
    }
}

impl MessagePhoto {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        imp.scope.unbind();
        imp.displayed_file_id.set(0);
        imp.displayed_max_size.set(0);
        imp.message.set(None);
        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.message_bubble.unbind();
    }

    fn target_max_size(&self) -> u32 {
        PHOTO_BASE_MAX_SIZE * (self.scale_factor().clamp(1, 3) as u32)
    }

    fn update_caption(&self, message: &model::Message) {
        self.imp()
            .message_bubble
            .set_label(message.formatted_markup());
    }

    fn update_photo(&self, message: &model::Message) {
        let scale_factor = self.scale_factor();
        let extracted = message.with_content(|content| {
            let tdlib::enums::MessageContent::MessagePhoto(data) = content else {
                return None;
            };
            let photo_size = if scale_factor > 2 {
                data.photo.sizes.last()
            } else {
                let type_ = if scale_factor > 1 { "y" } else { "x" };
                data.photo
                    .sizes
                    .iter()
                    .find(|s| s.r#type == type_)
                    .or_else(|| data.photo.sizes.last())
            }?;
            let aspect_ratio = if photo_size.height > 0 {
                photo_size.width as f64 / photo_size.height as f64
            } else {
                1.0
            };
            let local_path = if photo_size.photo.local.is_downloading_completed
                && !photo_size.photo.local.path.is_empty()
            {
                Some(photo_size.photo.local.path.clone())
            } else {
                None
            };
            let minithumb = data
                .photo
                .minithumbnail
                .as_ref()
                .filter(|m| !m.data.is_empty())
                .map(|m| m.data.clone());
            Some((photo_size.photo.id, aspect_ratio, local_path, minithumb))
        });

        let Some((file_id, aspect_ratio, local_path, minithumb_data)) = extracted else {
            return;
        };

        let imp = self.imp();
        imp.picture.set_aspect_ratio(aspect_ratio);

        let max_size = self.target_max_size();

        if file_id != 0
            && imp.displayed_file_id.get() == file_id
            && imp.displayed_max_size.get() == max_size
        {
            return;
        }

        // Fast path: O(1) hit in memory-bounded TextureCache (instant on scroll, zero blanking)
        if let Some(texture) = texture_cache::get_cached_file(file_id, max_size) {
            imp.displayed_file_id.set(file_id);
            imp.displayed_max_size.set(max_size);
            imp.scope.bump_generation();
            imp.picture.set_paintable(Some(&texture));
            return;
        }

        imp.displayed_file_id.set(file_id);
        imp.displayed_max_size.set(max_size);
        let gen = imp.scope.bump_generation();

        // Show cached texture (any size) or cached minithumbnail synchronously without blocking.
        let mut need_mini_decode = false;
        if let Some(any_tex) = texture_cache::get_cached_file_any_size(file_id) {
            imp.picture.set_paintable(Some(&any_tex));
        } else if let Some(minithumb) = minithumb_data
            .as_deref()
            .and_then(texture_cache::get_cached_minithumbnail)
        {
            imp.picture.set_paintable(Some(&minithumb));
        } else {
            imp.picture.set_paintable(gdk::Paintable::NONE);
            need_mini_decode = minithumb_data.is_some();
        }

        // Defer disk JPEG decoding / TDLib downloads briefly (45ms) so rows flying past
        // during fast flick-scrolling cancel on `unbind` without churning CPU/GPU/IO.
        let session = message.chat_().session_();
        imp.scope.schedule_once(
            "load",
            std::time::Duration::from_millis(45),
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                move || {
                    if !obj.imp().scope.is_current(gen) {
                        return;
                    }
                    if need_mini_decode {
                        if let Some(mini_data) = minithumb_data {
                            utils::spawn(clone!(
                                #[weak]
                                obj,
                                async move {
                                    if let Some(tex) =
                                        texture_cache::load_minithumbnail_async(mini_data).await
                                    {
                                        let imp = obj.imp();
                                        if imp.scope.is_current(gen)
                                            && imp.picture.paintable().is_none()
                                        {
                                            imp.picture.set_paintable(Some(&tex));
                                        }
                                    }
                                }
                            ));
                        }
                    }

                    if let Some(path) = local_path {
                        obj.load_photo(file_id, path, max_size, gen);
                    } else {
                        utils::spawn(clone!(
                            #[weak]
                            obj,
                            #[weak]
                            session,
                            async move {
                                obj.download_photo(file_id, max_size, gen, &session).await;
                            }
                        ));
                    }
                }
            ),
        );
    }

    async fn download_photo(
        &self,
        file_id: i32,
        max_size: u32,
        gen: u64,
        session: &model::ClientStateSession,
    ) {
        match session.download_file(file_id).await {
            Ok(file) => {
                if self.imp().scope.is_current(gen) {
                    self.load_photo(file_id, file.local.path, max_size, gen);
                }
            }
            Err(e) => {
                log::warn!("Failed to download a photo: {e:?}");
            }
        }
    }

    fn load_photo(&self, file_id: i32, path: String, max_size: u32, gen: u64) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Some(texture) =
                    texture_cache::load_file_texture(file_id, path, max_size).await
                {
                    if obj.imp().scope.is_current(gen) {
                        obj.imp().picture.set_paintable(Some(&texture));
                    }
                }
            }
        ));
    }
}
