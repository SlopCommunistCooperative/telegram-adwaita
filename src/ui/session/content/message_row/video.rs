use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/video.ui")]
    pub(crate) struct MessageVideo {
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) is_animation: Cell<bool>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) load_generation: Cell<u64>,
        pub(super) media_file: RefCell<Option<gtk::MediaFile>>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) picture: TemplateChild<ui::MediaPicture>,
        #[template_child]
        pub(super) indicator: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideo {
        const NAME: &'static str = "PaplMessageVideo";
        type Type = super::MessageVideo;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageVideo {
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

        fn dispose(&self) {
            if let Some(media) = self.media_file.take() {
                media.pause();
                media.clear();
            }
            if let (Some(message), Some(handler_id)) =
                (self.message.upgrade(), self.handler_id.take())
            {
                message.disconnect(handler_id);
            }
        }
    }

    impl WidgetImpl for MessageVideo {
        fn map(&self) {
            self.parent_map();
            if self.is_animation.get() {
                if let Some(media) = self.media_file.borrow().as_ref() {
                    media.play();
                }
            }
        }

        fn unmap(&self) {
            self.parent_unmap();
            if let Some(media) = self.media_file.borrow().as_ref() {
                media.pause();
            }
        }
    }

    impl ui::MessageBaseImpl for MessageVideo {}
}

glib::wrapper! {
    pub(crate) struct MessageVideo(ObjectSubclass<imp::MessageVideo>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVideo {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            if imp.is_animation.get() && self.is_mapped() {
                if let Some(media) = imp.media_file.borrow().as_ref() {
                    media.play();
                }
            }
            return;
        }

        if let (Some(old_message), Some(handler_id)) = (old_message, imp.handler_id.take()) {
            old_message.disconnect(handler_id);
        }

        imp.message.set(Some(message));
        imp.message_bubble.update_from_message(message, true);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_content(message);
            }
        ));
        imp.handler_id.replace(Some(handler_id));

        self.update_content(message);

        self.notify("message");
    }
}

impl MessageVideo {
    pub(crate) fn pause_media(&self) {
        if let Some(media) = self.imp().media_file.borrow().as_ref() {
            media.pause();
        }
    }

    fn clear_media(&self) {
        if let Some(media) = self.imp().media_file.take() {
            media.pause();
            media.clear();
        }
    }

    fn update_content(&self, message: &model::Message) {
        let imp = self.imp();
        let content = message.content().0;
        let session = message.chat_().session_();

        let (file, aspect_ratio, minithumbnail) =
            if let tdlib::enums::MessageContent::MessageAnimation(data) = content {
                imp.indicator.set_label("GIF");
                imp.is_animation.set(true);
                let ratio = if data.animation.height > 0 {
                    data.animation.width as f64 / data.animation.height as f64
                } else {
                    1.0
                };
                (data.animation.animation, ratio, data.animation.minithumbnail)
            } else if let tdlib::enums::MessageContent::MessageVideo(data) = content {
                self.update_remaining_time(data.video.duration as i64);
                imp.is_animation.set(false);
                let ratio = if data.video.height > 0 {
                    data.video.width as f64 / data.video.height as f64
                } else {
                    1.0
                };
                (data.video.video, ratio, data.video.minithumbnail)
            } else {
                return;
            };

        imp.message_bubble.set_label(message.formatted_markup());
        imp.picture.set_aspect_ratio(aspect_ratio);

        let file_id = file.id;
        if file_id != 0 && imp.displayed_file_id.get() == file_id && imp.media_file.borrow().is_some()
        {
            if imp.is_animation.get() && self.is_mapped() {
                if let Some(media) = imp.media_file.borrow().as_ref() {
                    media.play();
                }
            }
            return;
        }

        self.clear_media();
        imp.displayed_file_id.set(file_id);
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        if file.local.is_downloading_completed && !file.local.path.is_empty() {
            self.load_video(&file.local.path);
        } else {
            let minithumb = minithumbnail
                .as_ref()
                .and_then(|m| texture_cache::get_or_decode_minithumbnail(&m.data));
            imp.picture.set_paintable(minithumb.as_ref());

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                async move {
                    obj.download_video(file_id, gen, &session).await;
                }
            ));
        }
    }

    async fn download_video(&self, file_id: i32, gen: u64, session: &model::ClientStateSession) {
        match session.download_file(file_id).await {
            Ok(file) => {
                if self.imp().load_generation.get() == gen {
                    self.load_video(&file.local.path);
                }
            }
            Err(e) => {
                log::warn!("Failed to download a video: {e:?}");
            }
        }
    }

    fn load_video(&self, path: &str) {
        let imp = self.imp();

        let media = gtk::MediaFile::for_filename(path);
        media.set_muted(true);
        media.set_loop(true);

        if imp.is_animation.get() && self.is_mapped() {
            media.play();
        } else {
            media.pause();
        }

        if !imp.is_animation.get() {
            media.connect_timestamp_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    let time = (media.duration() - media.timestamp()) / 1_000_000;
                    obj.update_remaining_time(time);
                }
            ));
        }

        imp.picture.set_paintable(Some(&media));
        imp.media_file.replace(Some(media));
    }

    fn update_remaining_time(&self, time: i64) {
        let imp = self.imp();
        let time = time.max(0);
        let seconds = time % 60;
        let minutes = (time % (60 * 60)) / 60;
        let hours = time / (60 * 60);

        if hours > 0 {
            imp.indicator
                .set_label(&format!("{hours}:{minutes:02}:{seconds:02}"));
        } else {
            imp.indicator.set_label(&format!("{minutes}:{seconds:02}"));
        }
    }
}
