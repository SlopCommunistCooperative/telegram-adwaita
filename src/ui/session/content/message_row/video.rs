use std::cell::Cell;
use std::cell::RefCell;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::session::content::media_viewer::MediaViewer;
use crate::ui::MessageBaseExt;
use crate::utils;

const VIDEO_THUMB_MAX_SIZE: u32 = 480;
/// Cap simultaneously auto-playing animation/video GStreamer pipelines in the feed
/// so long chats never exhaust Linux file descriptors (`EMFILE`).
const MAX_ACTIVE_FEED_MEDIA_FILES: usize = 6;
static ACTIVE_FEED_MEDIA_FILES: AtomicUsize = AtomicUsize::new(0);

fn try_acquire_feed_media_slot() -> bool {
    let mut current = ACTIVE_FEED_MEDIA_FILES.load(Ordering::Relaxed);
    while current < MAX_ACTIVE_FEED_MEDIA_FILES {
        match ACTIVE_FEED_MEDIA_FILES.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
    false
}

fn release_feed_media_slot() {
    let _ = ACTIVE_FEED_MEDIA_FILES.fetch_update(
        Ordering::AcqRel,
        Ordering::Relaxed,
        |cur| cur.checked_sub(1),
    );
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/video.ui")]
    pub(crate) struct MessageVideo {
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) is_animation: Cell<bool>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) media_generation: Cell<u64>,
        pub(super) thumb_generation: Cell<u64>,
        pub(super) is_downloading: Cell<bool>,
        pub(super) duration_secs: Cell<i64>,
        pub(super) file_size: Cell<i64>,
        pub(super) holds_media_slot: Cell<bool>,
        pub(super) local_path: RefCell<Option<String>>,
        pub(super) fallback_texture: RefCell<Option<gdk::Texture>>,
        pub(super) media_loaded: Cell<bool>,
        pub(super) media_file: RefCell<Option<ui::PlayerStream>>,
        pub(super) map_timer: RefCell<Option<glib::SourceId>>,
        pub(super) play_button: RefCell<Option<gtk::Button>>,
        pub(super) viewer_button: RefCell<Option<gtk::Button>>,
        pub(super) loading_spinner: RefCell<Option<adw::Spinner>>,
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

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let play_button = gtk::Button::builder()
                .icon_name("media-playback-start-symbolic")
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .width_request(48)
                .height_request(48)
                .tooltip_text(gettext("Play / Pause"))
                .visible(false)
                .build();
            play_button.add_css_class("osd");
            play_button.add_css_class("circular");
            play_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.on_activate_play();
                }
            ));

            let loading_spinner = adw::Spinner::builder()
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .width_request(32)
                .height_request(32)
                .visible(false)
                .build();

            let viewer_button = gtk::Button::builder()
                .icon_name("view-fullscreen-symbolic")
                .halign(gtk::Align::End)
                .valign(gtk::Align::Start)
                .margin_top(6)
                .margin_end(6)
                .tooltip_text(gettext("Open in Media Viewer"))
                .visible(false)
                .build();
            viewer_button.add_css_class("osd");
            viewer_button.add_css_class("circular");
            viewer_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.open_viewer();
                }
            ));

            if let Some(overlay) = self.picture.parent().and_downcast::<gtk::Overlay>() {
                overlay.add_overlay(&play_button);
                overlay.add_overlay(&loading_spinner);
                overlay.add_overlay(&viewer_button);
            }

            self.play_button.replace(Some(play_button));
            self.loading_spinner.replace(Some(loading_spinner));
            self.viewer_button.replace(Some(viewer_button));

            let click = gtk::GestureClick::new();
            click.set_button(gtk::gdk::BUTTON_PRIMARY);
            click.connect_released(clone!(
                #[weak]
                obj,
                move |gesture, n_press, _, _| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if n_press == 2 && !obj.imp().is_animation.get() {
                        obj.open_viewer();
                    } else {
                        obj.on_activate_play();
                    }
                }
            ));
            self.picture.add_controller(click);
        }

        fn dispose(&self) {
            self.obj().unbind();
            if let Some(media) = self.media_file.take() {
                media.unload();
            }
        }
    }

    impl WidgetImpl for MessageVideo {
        fn map(&self) {
            self.parent_map();
            if self.is_animation.get() && crate::application::autoplay_animations() {
                self.obj().schedule_animation_start();
            }
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().teardown_media_and_restore_thumb();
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
            if imp.is_animation.get()
                && imp.media_loaded.get()
                && self.is_mapped()
                && crate::application::autoplay_animations()
            {
                let media = imp.media_file.borrow().clone();
                if let Some(media) = media {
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
    /// Disconnects signal handlers, invalidates pending loads, releases active streams, and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) = (imp.message.upgrade(), imp.handler_id.take()) {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        imp.media_generation
            .set(imp.media_generation.get().wrapping_add(1));
        imp.thumb_generation
            .set(imp.thumb_generation.get().wrapping_add(1));
        imp.is_downloading.set(false);
        imp.displayed_file_id.set(0);
        imp.local_path.replace(None);
        imp.fallback_texture.replace(None);
        self.clear_media();
        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.message_bubble.unbind();
        self.update_overlay_controls();
    }

    pub(crate) fn pause_media(&self) {
        if self.imp().is_animation.get() || !self.is_mapped() {
            self.teardown_media_and_restore_thumb();
        } else {
            if self.imp().media_loaded.get() {
                let media = self.imp().media_file.borrow().clone();
                if let Some(media) = media {
                    media.pause();
                }
            }
            self.update_overlay_controls();
        }
    }

    fn teardown_media_and_restore_thumb(&self) {
        let had_media = self.imp().media_loaded.get();
        self.clear_media();
        if had_media {
            let fallback = self.imp().fallback_texture.borrow().clone();
            self.imp().picture.set_paintable(fallback.as_ref());
        }
        self.update_overlay_controls();
    }

    pub(crate) fn open_viewer(&self) {
        self.pause_media();
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let parent = self.root().and_downcast::<gtk::Window>();
        MediaViewer::open_message(parent.as_ref(), &message);
    }

    fn on_activate_play(&self) {
        let imp = self.imp();

        if imp.media_loaded.get() {
            let media = imp.media_file.borrow().clone();
            if let Some(media) = media {
                if media.is_playing() {
                    media.pause();
                } else {
                    if !imp.is_animation.get() {
                        media.set_muted(false);
                    }
                    media.play();
                }
                self.update_overlay_controls();
                return;
            }
        }

        if imp.is_downloading.get() {
            return;
        }

        let local_path = imp.local_path.borrow().clone();
        if let Some(path) = local_path {
            self.load_video(&path, true);
            return;
        }

        let file_id = imp.displayed_file_id.get();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        if file_id == 0 {
            return;
        }

        let session = message.chat_().session_();
        let gen = imp.media_generation.get();
        imp.is_downloading.set(true);
        self.update_overlay_controls();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                obj.download_video(file_id, gen, &session, true).await;
            }
        ));
    }

    fn ensure_animation_started(&self) {
        let imp = self.imp();
        if !imp.is_animation.get()
            || !self.is_mapped()
            || !crate::application::autoplay_animations()
        {
            return;
        }
        if imp.media_loaded.get() || imp.is_downloading.get() {
            return;
        }

        let local_path = imp.local_path.borrow().clone();
        if let Some(path) = local_path {
            self.load_video(&path, true);
            return;
        }

        let file_id = imp.displayed_file_id.get();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        if file_id == 0 {
            return;
        }

        let session = message.chat_().session_();
        let gen = imp.media_generation.get();
        imp.is_downloading.set(true);
        self.update_overlay_controls();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                obj.download_video(file_id, gen, &session, true).await;
            }
        ));
    }

    fn schedule_animation_start(&self) {
        let imp = self.imp();
        if !imp.is_animation.get()
            || !self.is_mapped()
            || !crate::application::autoplay_animations()
            || imp.media_loaded.get()
            || imp.map_timer.borrow().is_some()
        {
            return;
        }
        let gen = imp.media_generation.get();
        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(220),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().map_timer.take();
                    if obj.imp().media_generation.get() == gen
                        && obj.is_mapped()
                        && crate::application::autoplay_animations()
                    {
                        obj.ensure_animation_started();
                    }
                }
            ),
        );
        imp.map_timer.replace(Some(source_id));
    }

    fn clear_media(&self) {
        let imp = self.imp();
        if let Some(id) = imp.map_timer.take() {
            id.remove();
        }
        if imp.media_loaded.replace(false) {
            if let Some(media) = imp.media_file.borrow().as_ref() {
                media.unload();
            }
        }
        if imp.holds_media_slot.replace(false) {
            release_feed_media_slot();
        }
    }

    fn update_content(&self, message: &model::Message) {
        let imp = self.imp();
        let content = message.content().0;
        let session = message.chat_().session_();

        let (file, aspect_ratio, minithumbnail, thumbnail, is_animation, duration, size) =
            match content {
                tdlib::enums::MessageContent::MessageAnimation(data) => {
                    let ratio = if data.animation.height > 0 && data.animation.width > 0 {
                        data.animation.width as f64 / data.animation.height as f64
                    } else {
                        1.0
                    };
                    let size = data
                        .animation
                        .animation
                        .size
                        .max(data.animation.animation.expected_size);
                    (
                        data.animation.animation,
                        ratio,
                        data.animation.minithumbnail,
                        data.animation.thumbnail,
                        true,
                        data.animation.duration as i64,
                        size,
                    )
                }
                tdlib::enums::MessageContent::MessageVideo(data) => {
                    let ratio = if data.video.height > 0 && data.video.width > 0 {
                        data.video.width as f64 / data.video.height as f64
                    } else {
                        1.0
                    };
                    let size = data.video.video.size.max(data.video.video.expected_size);
                    let thumb = data.video.thumbnail.or_else(|| {
                        data.cover.and_then(|photo| {
                            photo.sizes.into_iter().last().map(|ps| tdlib::types::Thumbnail {
                                format: tdlib::enums::ThumbnailFormat::Jpeg,
                                width: ps.width,
                                height: ps.height,
                                file: ps.photo,
                            })
                        })
                    });
                    (
                        data.video.video,
                        ratio,
                        data.video.minithumbnail,
                        thumb,
                        false,
                        data.video.duration as i64,
                        size,
                    )
                }
                _ => return,
            };

        imp.is_animation.set(is_animation);
        imp.duration_secs.set(duration);
        imp.file_size.set(size);
        if let Some(viewer_btn) = imp.viewer_button.borrow().as_ref() {
            viewer_btn.set_visible(true);
        }

        imp.message_bubble.set_label(message.formatted_markup());
        imp.picture.set_aspect_ratio(aspect_ratio);
        self.update_idle_badge();

        let file_id = file.id;
        let ready_local_path =
            if file.local.is_downloading_completed && !file.local.path.is_empty() {
                Some(file.local.path.clone())
            } else {
                None
            };

        if file_id != 0
            && imp.displayed_file_id.get() == file_id
            && imp.media_loaded.get()
        {
            if is_animation && self.is_mapped() && crate::application::autoplay_animations() {
                let media = imp.media_file.borrow().clone();
                if let Some(media) = media {
                    media.play();
                }
            }
            self.update_overlay_controls();
            return;
        }

        self.clear_media();
        imp.displayed_file_id.set(file_id);
        imp.is_downloading.set(false);
        imp.local_path.replace(ready_local_path.clone());
        let media_gen = imp.media_generation.get().wrapping_add(1);
        imp.media_generation.set(media_gen);

        // Always load lightweight thumbnail/minithumbnail preview first — never auto-decode
        // or auto-play full videos across the feed.
        self.load_thumbnail_preview(minithumbnail, thumbnail, &session);

        if is_animation && self.is_mapped() && crate::application::autoplay_animations() {
            self.schedule_animation_start();
        }

        self.update_overlay_controls();
    }

    fn load_thumbnail_preview(
        &self,
        minithumbnail: Option<tdlib::types::Minithumbnail>,
        thumbnail: Option<tdlib::types::Thumbnail>,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        let thumb_gen = imp.thumb_generation.get().wrapping_add(1);
        imp.thumb_generation.set(thumb_gen);

        if let Some(ref thumb) = thumbnail {
            let is_image_thumb = matches!(
                thumb.format,
                tdlib::enums::ThumbnailFormat::Jpeg
                    | tdlib::enums::ThumbnailFormat::Png
                    | tdlib::enums::ThumbnailFormat::Webp
            );
            if is_image_thumb {
                if let Some(tex) =
                    texture_cache::get_cached_file(thumb.file.id, VIDEO_THUMB_MAX_SIZE)
                {
                    imp.fallback_texture.replace(Some(tex.clone()));
                    imp.picture.set_paintable(Some(&tex));
                    return;
                }
            }
        }

        let minithumb = minithumbnail
            .as_ref()
            .and_then(|m| texture_cache::get_or_decode_minithumbnail(&m.data));
        imp.fallback_texture.replace(minithumb.clone());
        imp.picture.set_paintable(minithumb.as_ref());

        let Some(thumb) = thumbnail else {
            return;
        };
        let is_image_thumb = matches!(
            thumb.format,
            tdlib::enums::ThumbnailFormat::Jpeg
                | tdlib::enums::ThumbnailFormat::Png
                | tdlib::enums::ThumbnailFormat::Webp
        );
        if !is_image_thumb || thumb.file.id == 0 {
            return;
        }

        let thumb_file_id = thumb.file.id;
        if thumb.file.local.is_downloading_completed && !thumb.file.local.path.is_empty() {
            let path = thumb.file.local.path;
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    if let Some(tex) = texture_cache::load_file_texture(
                        thumb_file_id,
                        path,
                        VIDEO_THUMB_MAX_SIZE,
                    )
                    .await
                    {
                        let imp = obj.imp();
                        if imp.thumb_generation.get() == thumb_gen {
                            imp.fallback_texture.replace(Some(tex.clone()));
                            if !imp.media_loaded.get() {
                                imp.picture.set_paintable(Some(&tex));
                            }
                        }
                    }
                }
            ));
        } else {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                async move {
                    if let Ok(file) = session.download_file(thumb_file_id).await {
                        if obj.imp().thumb_generation.get() != thumb_gen {
                            return;
                        }
                        if let Some(tex) = texture_cache::load_file_texture(
                            thumb_file_id,
                            file.local.path,
                            VIDEO_THUMB_MAX_SIZE,
                        )
                        .await
                        {
                            let imp = obj.imp();
                            if imp.thumb_generation.get() == thumb_gen {
                                imp.fallback_texture.replace(Some(tex.clone()));
                                if !imp.media_loaded.get() {
                                    imp.picture.set_paintable(Some(&tex));
                                }
                            }
                        }
                    }
                }
            ));
        }
    }

    async fn download_video(
        &self,
        file_id: i32,
        gen: u64,
        session: &model::ClientStateSession,
        play_when_ready: bool,
    ) {
        match session.download_file(file_id).await {
            Ok(file) => {
                let imp = self.imp();
                if imp.media_generation.get() == gen {
                    imp.is_downloading.set(false);
                    imp.local_path.replace(Some(file.local.path.clone()));
                    let should_play = play_when_ready
                        && (!imp.is_animation.get()
                            || (self.is_mapped() && crate::application::autoplay_animations()));
                    self.load_video(&file.local.path, should_play);
                }
            }
            Err(e) => {
                log::warn!("Failed to download a video: {e:?}");
                let imp = self.imp();
                if imp.media_generation.get() == gen {
                    imp.is_downloading.set(false);
                    self.update_overlay_controls();
                }
            }
        }
    }

    fn ensure_player_stream(&self) -> ui::PlayerStream {
        let imp = self.imp();
        if let Some(media) = imp.media_file.borrow().as_ref() {
            return media.clone();
        }

        let media = ui::PlayerStream::new();

        media.connect_playing_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if obj.imp().media_loaded.get() {
                    obj.update_overlay_controls();
                }
            }
        ));

        media.connect_ended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if imp.media_loaded.get() && media.is_ended() && !imp.is_animation.get() {
                    obj.update_idle_badge();
                    obj.update_overlay_controls();
                }
            }
        ));

        media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if imp.media_loaded.get() && !imp.is_animation.get() && media.is_playing() {
                    let time = (media.duration() - media.timestamp()) / 1_000_000;
                    obj.update_remaining_time(time);
                }
            }
        ));

        imp.media_file.replace(Some(media.clone()));
        media
    }

    fn load_video(&self, path: &str, autoplay: bool) {
        let imp = self.imp();
        let is_animation = imp.is_animation.get();

        self.clear_media();
        if is_animation {
            if !self.is_mapped() || !try_acquire_feed_media_slot() {
                return;
            }
            imp.holds_media_slot.set(true);
        }

        let media = self.ensure_player_stream();
        media.set_muted(is_animation);
        media.set_loop(is_animation);
        media.load(path);
        imp.media_loaded.set(true);

        imp.picture.set_paintable(Some(&media));

        if autoplay && self.is_mapped() {
            media.play();
        } else {
            media.pause();
        }
        self.update_overlay_controls();
    }

    fn update_overlay_controls(&self) {
        let imp = self.imp();
        let is_downloading = imp.is_downloading.get();
        let is_playing = imp.media_loaded.get()
            && imp
                .media_file
                .borrow()
                .as_ref()
                .map(|m| m.is_playing())
                .unwrap_or(false);

        if let Some(spinner) = imp.loading_spinner.borrow().as_ref() {
            spinner.set_visible(is_downloading);
        }
        if let Some(play_btn) = imp.play_button.borrow().as_ref() {
            play_btn.set_visible(!is_downloading && !is_playing);
        }
    }

    fn update_idle_badge(&self) {
        let imp = self.imp();
        let size = imp.file_size.get();
        let size_str = (size > 0).then(|| glib::format_size(size as u64));

        if imp.is_animation.get() {
            if let Some(s) = size_str {
                imp.indicator.set_label(&format!("GIF • {s}"));
            } else {
                imp.indicator.set_label("GIF");
            }
        } else {
            let dur = format_duration(imp.duration_secs.get());
            if let Some(s) = size_str {
                imp.indicator.set_label(&format!("{dur} • {s}"));
            } else {
                imp.indicator.set_label(&dur);
            }
        }
    }

    fn update_remaining_time(&self, time: i64) {
        self.imp().indicator.set_label(&format_duration(time));
    }
}

fn format_duration(time: i64) -> String {
    let time = time.max(0);
    let seconds = time % 60;
    let minutes = (time % (60 * 60)) / 60;
    let hours = time / (60 * 60);

    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
