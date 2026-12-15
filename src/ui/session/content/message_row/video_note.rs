use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

use crate::services::media_playback;
use crate::services::media_playback::MediaKind;
use crate::services::media_playback::MediaPlaybackService;
use crate::services::media_playback::MediaTrack;
use crate::model;
use crate::strings;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const VIDEO_NOTE_SIZE: i32 = 200;
const VIDEO_NOTE_RADIUS: f32 = 100.0;
const VIDEO_NOTE_THUMB_SIZE: u32 = 400;

mod clip_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(super) struct CircleClipBin;

    #[glib::object_subclass]
    impl ObjectSubclass for CircleClipBin {
        const NAME: &'static str = "PaplCircleClipBin";
        type Type = super::CircleClipBin;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for CircleClipBin {}

    impl WidgetImpl for CircleClipBin {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let w = widget.width() as f32;
            let h = widget.height() as f32;
            if w > 0.0 && h > 0.0 {
                let radius = (w.min(h) * 0.5).min(VIDEO_NOTE_RADIUS);
                let rect = graphene::Rect::new(0.0, 0.0, w, h);
                let rounded = gsk::RoundedRect::from_rect(rect, radius);
                snapshot.push_rounded_clip(&rounded);
                if let Some(child) = widget.child() {
                    widget.snapshot_child(&child, snapshot);
                }
                snapshot.pop();
            } else if let Some(child) = widget.child() {
                widget.snapshot_child(&child, snapshot);
            }
        }
    }

    impl BinImpl for CircleClipBin {}
}

glib::wrapper! {
    struct CircleClipBin(ObjectSubclass<clip_imp::CircleClipBin>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl CircleClipBin {
    fn new() -> Self {
        glib::Object::new()
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageVideoNote {
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) media_generation: Cell<u64>,
        pub(super) thumb_generation: Cell<u64>,
        pub(super) is_downloading: Cell<bool>,
        pub(super) is_muted: Cell<bool>,
        pub(super) media_loaded: Cell<bool>,
        pub(super) duration_secs: Cell<i64>,
        pub(super) active_ids: Cell<Option<(i64, i64)>>,
        pub(super) local_path: RefCell<Option<String>>,
        pub(super) thumb_paintable: RefCell<Option<gdk::Paintable>>,
        pub(super) media_file: RefCell<Option<ui::PlayerStream>>,

        pub(super) picture: RefCell<Option<gtk::Picture>>,
        pub(super) duration_label: RefCell<Option<gtk::Label>>,
        pub(super) play_button: RefCell<Option<gtk::Button>>,
        pub(super) mute_button: RefCell<Option<gtk::Button>>,
        pub(super) spinner: RefCell<Option<adw::Spinner>>,
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideoNote {
        const NAME: &'static str = "PaplMessageVideoNote";
        type Type = super::MessageVideoNote;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("messagevideonote");
        }
    }

    impl ObjectImpl for MessageVideoNote {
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
                "message" => {
                    if let Ok(Some(msg)) = value.get::<Option<model::Message>>() {
                        obj.set_message(&msg);
                    } else {
                        obj.unbind();
                    }
                }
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
            self.obj().build_ui();
        }

        fn dispose(&self) {
            self.obj().unbind();
            if let Some(media) = self.media_file.take() {
                media.unload();
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageVideoNote {
        fn unmap(&self) {
            self.parent_unmap();
            self.obj().clear_media();
            self.obj().update_controls_state();
        }
    }

    impl ui::MessageBaseImpl for MessageVideoNote {}
}

glib::wrapper! {
    pub(crate) struct MessageVideoNote(ObjectSubclass<imp::MessageVideoNote>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVideoNote {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old_message), Some(handler_id)) = (old_message, imp.handler_id.take()) {
            old_message.disconnect(handler_id);
        }

        imp.message.set(Some(message));
        if let Some(indicators) = imp.indicators.borrow().as_ref() {
            indicators.set_message(message.upcast_ref());
        }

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

impl MessageVideoNote {
    /// Pauses playback, disconnects signal handlers, and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        self.pause_media();
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) = (imp.message.upgrade(), imp.handler_id.take()) {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(indicators) = imp.indicators.borrow().as_ref() {
            indicators.unbind();
        }
    }

    pub(crate) fn pause_media(&self) {
        self.clear_media();
        self.update_controls_state();
    }

    fn pause_media_from_service(&self) {
        let media = self.imp().media_file.borrow().clone();
        if let Some(media) = media {
            media.pause();
        }
        self.update_controls_state();
    }

    fn clear_media(&self) {
        let imp = self.imp();
        if let Some((chat_id, message_id)) = imp.active_ids.take() {
            MediaPlaybackService::global().notify_external_stopped(chat_id, message_id);
        }
        if imp.media_loaded.replace(false) {
            if let Some(media) = imp.media_file.borrow().as_ref() {
                media.unload();
            }
        }
        if let Some(pic) = imp.picture.borrow().as_ref() {
            let thumb = imp.thumb_paintable.borrow();
            pic.set_paintable(thumb.as_ref());
        }
    }

    fn register_with_service(&self, path: &str) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat_id = message.chat_().id();
        let message_id = message.id();
        imp.active_ids.set(Some((chat_id, message_id)));

        let track = MediaTrack {
            kind: MediaKind::VideoNote,
            chat_id,
            message_id,
            title: strings::message_sender(&message.sender(), true),
            subtitle: gettext("Video Message"),
            local_path: path.to_string(),
            duration_secs: imp.duration_secs.get(),
        };

        MediaPlaybackService::global().register_external_playback(
            track,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.pause_media_from_service();
                }
            ),
        );
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let overlay = gtk::Overlay::builder()
            .width_request(VIDEO_NOTE_SIZE)
            .height_request(VIDEO_NOTE_SIZE)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .build();
        overlay.set_parent(self);

        let picture = gtk::Picture::builder()
            .width_request(VIDEO_NOTE_SIZE)
            .height_request(VIDEO_NOTE_SIZE)
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["video-note-clip"])
            .build();

        let clip_bin = CircleClipBin::new();
        clip_bin.set_size_request(VIDEO_NOTE_SIZE, VIDEO_NOTE_SIZE);
        clip_bin.set_halign(gtk::Align::Center);
        clip_bin.set_valign(gtk::Align::Center);
        clip_bin.set_overflow(gtk::Overflow::Hidden);
        clip_bin.add_css_class("video-note-clip");
        clip_bin.set_child(Some(&picture));

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, _, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                obj.toggle_play_pause();
            }
        ));
        clip_bin.add_controller(click);

        let duration_label = gtk::Label::builder()
            .label("0:00")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_top(6)
            .margin_start(6)
            .build();
        duration_label.add_css_class("osd-indicator");

        let mute_button = gtk::Button::builder()
            .icon_name("audio-volume-high-symbolic")
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(6)
            .margin_end(6)
            .tooltip_text(gettext("Mute / Unmute"))
            .build();
        mute_button.add_css_class("osd");
        mute_button.add_css_class("circular");
        mute_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_mute()
        ));

        let play_button = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .width_request(44)
            .height_request(44)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Play / Pause Video Message"))
            .build();
        play_button.add_css_class("osd");
        play_button.add_css_class("circular");
        play_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_play_pause()
        ));

        let spinner = adw::Spinner::builder()
            .width_request(28)
            .height_request(28)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();

        let indicators = glib::Object::new::<ui::MessageIndicators>();
        indicators.set_halign(gtk::Align::End);
        indicators.set_valign(gtk::Align::End);
        indicators.set_margin_bottom(6);
        indicators.set_margin_end(6);
        indicators.add_css_class("osd-indicator");

        overlay.set_child(Some(&clip_bin));
        overlay.add_overlay(&duration_label);
        overlay.add_overlay(&mute_button);
        overlay.add_overlay(&play_button);
        overlay.add_overlay(&spinner);
        overlay.add_overlay(&indicators);

        imp.picture.replace(Some(picture));
        imp.duration_label.replace(Some(duration_label));
        imp.play_button.replace(Some(play_button));
        imp.mute_button.replace(Some(mute_button));
        imp.spinner.replace(Some(spinner));
        imp.indicators.replace(Some(indicators));
    }

    fn update_content(&self, message: &model::Message) {
        let imp = self.imp();
        let tdlib::enums::MessageContent::MessageVideoNote(data) = message.content().0 else {
            return;
        };

        let session = message.chat_().session_();
        let duration_secs = data.video_note.duration as i64;
        imp.duration_secs.set(duration_secs);
        self.update_duration_label(duration_secs);

        let file = data.video_note.video;
        let file_id = file.id;
        let ready_path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
            Some(file.local.path.clone())
        } else {
            None
        };

        if file_id != 0
            && imp.displayed_file_id.get() == file_id
            && imp.media_loaded.get()
        {
            self.update_controls_state();
            return;
        }

        self.clear_media();
        imp.displayed_file_id.set(file_id);
        imp.is_downloading.set(false);
        imp.local_path.replace(ready_path);
        imp.media_generation
            .set(imp.media_generation.get().wrapping_add(1));

        self.load_thumbnail_preview(
            data.video_note.minithumbnail,
            data.video_note.thumbnail,
            &session,
        );
        self.update_controls_state();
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
            let is_img = matches!(
                thumb.format,
                tdlib::enums::ThumbnailFormat::Jpeg
                    | tdlib::enums::ThumbnailFormat::Png
                    | tdlib::enums::ThumbnailFormat::Webp
            );
            if is_img {
                if let Some(tex) =
                    texture_cache::get_cached_file(thumb.file.id, VIDEO_NOTE_THUMB_SIZE)
                {
                    let paintable: gdk::Paintable = tex.upcast();
                    imp.thumb_paintable.replace(Some(paintable.clone()));
                    if !imp.media_loaded.get() {
                        if let Some(pic) = imp.picture.borrow().as_ref() {
                            pic.set_paintable(Some(&paintable));
                        }
                    }
                    return;
                }
            }
        }

        let minithumb = minithumbnail
            .as_ref()
            .and_then(|m| texture_cache::get_or_decode_minithumbnail(&m.data));
        let mini_paintable = minithumb.map(|t| t.upcast::<gdk::Paintable>());
        imp.thumb_paintable.replace(mini_paintable.clone());
        if !imp.media_loaded.get() {
            if let Some(pic) = imp.picture.borrow().as_ref() {
                pic.set_paintable(mini_paintable.as_ref());
            }
        }

        let Some(thumb) = thumbnail else {
            return;
        };
        let is_img = matches!(
            thumb.format,
            tdlib::enums::ThumbnailFormat::Jpeg
                | tdlib::enums::ThumbnailFormat::Png
                | tdlib::enums::ThumbnailFormat::Webp
        );
        if !is_img || thumb.file.id == 0 {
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
                        VIDEO_NOTE_THUMB_SIZE,
                    )
                    .await
                    {
                        let imp = obj.imp();
                        if imp.thumb_generation.get() == thumb_gen {
                            let paintable: gdk::Paintable = tex.upcast();
                            imp.thumb_paintable.replace(Some(paintable.clone()));
                            if !imp.media_loaded.get() {
                                if let Some(pic) = imp.picture.borrow().as_ref() {
                                    pic.set_paintable(Some(&paintable));
                                }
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
                            VIDEO_NOTE_THUMB_SIZE,
                        )
                        .await
                        {
                            let imp = obj.imp();
                            if imp.thumb_generation.get() == thumb_gen {
                                let paintable: gdk::Paintable = tex.upcast();
                                imp.thumb_paintable.replace(Some(paintable.clone()));
                                if !imp.media_loaded.get() {
                                    if let Some(pic) = imp.picture.borrow().as_ref() {
                                        pic.set_paintable(Some(&paintable));
                                    }
                                }
                            }
                        }
                    }
                }
            ));
        }
    }

    fn toggle_play_pause(&self) {
        let imp = self.imp();
        if imp.media_loaded.get() {
            if let Some(media) = imp.media_file.borrow().clone() {
                if media.error().is_none() {
                    if media.is_playing() {
                        media.pause();
                        if let Some((chat_id, message_id)) = imp.active_ids.get() {
                            MediaPlaybackService::global()
                                .notify_external_paused(chat_id, message_id);
                        }
                    } else {
                        let path = imp.local_path.borrow().clone().unwrap_or_default();
                        self.register_with_service(&path);
                        if media.is_ended() {
                            media.seek(0);
                        }
                        media.play();
                    }
                    self.update_controls_state();
                    return;
                }
            }
        }

        if imp.is_downloading.get() {
            return;
        }

        let local_path = imp.local_path.borrow().clone();
        if let Some(path) = local_path {
            self.load_and_play(&path);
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
        self.update_controls_state();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                match session.download_file(file_id).await {
                    Ok(file) => {
                        let imp = obj.imp();
                        if imp.media_generation.get() == gen {
                            imp.is_downloading.set(false);
                            imp.local_path.replace(Some(file.local.path.clone()));
                            obj.load_and_play(&file.local.path);
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to download video note: {e:?}");
                        let imp = obj.imp();
                        if imp.media_generation.get() == gen {
                            imp.is_downloading.set(false);
                            obj.update_controls_state();
                        }
                    }
                }
            }
        ));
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
                    obj.update_controls_state();
                }
            }
        ));

        media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if imp.media_loaded.get() && media.is_playing() {
                    let rem = (media.duration() - media.timestamp()) / 1_000_000;
                    obj.update_duration_label(rem);
                }
            }
        ));

        media.connect_ended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if imp.media_loaded.get() && media.is_ended() {
                    if let Some((chat_id, message_id)) = imp.active_ids.take() {
                        MediaPlaybackService::global().notify_external_stopped(chat_id, message_id);
                    }
                    let dur = imp.duration_secs.get();
                    obj.update_duration_label(dur);
                    obj.update_controls_state();
                }
            }
        ));

        media.connect_error_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if let Some(err) = media.error() {
                    log::warn!("Video note playback error: {err}");
                    let imp = obj.imp();
                    if imp.media_loaded.get() {
                        if let Some((chat_id, message_id)) = imp.active_ids.take() {
                            MediaPlaybackService::global()
                                .notify_external_stopped(chat_id, message_id);
                        }
                        obj.update_controls_state();
                    }
                }
            }
        ));

        imp.media_file.replace(Some(media.clone()));
        media
    }

    fn load_and_play(&self, path: &str) {
        let imp = self.imp();
        self.register_with_service(path);

        let media = self.ensure_player_stream();
        media.set_looped(false);
        media.set_muted(imp.is_muted.get());
        imp.media_loaded.set(true);

        if let Some(pic) = imp.picture.borrow().as_ref() {
            pic.set_paintable(Some(&media));
        }
        media.play_path(std::path::Path::new(path));
        self.update_controls_state();
    }

    fn toggle_mute(&self) {
        let imp = self.imp();
        let next_muted = !imp.is_muted.get();
        imp.is_muted.set(next_muted);
        let media = imp.media_file.borrow().clone();
        if let Some(media) = media {
            media.set_muted(next_muted);
        }
        self.update_controls_state();
    }

    fn update_controls_state(&self) {
        let imp = self.imp();
        let is_downloading = imp.is_downloading.get();
        let is_playing = imp.media_loaded.get()
            && imp
                .media_file
                .borrow()
                .as_ref()
                .is_some_and(|m| m.is_playing());
        let is_muted = imp.is_muted.get();

        if let Some(spinner) = imp.spinner.borrow().as_ref() {
            spinner.set_visible(is_downloading);
        }
        if let Some(btn) = imp.play_button.borrow().as_ref() {
            btn.set_visible(!is_downloading && !is_playing);
        }
        if let Some(mute_btn) = imp.mute_button.borrow().as_ref() {
            mute_btn.set_icon_name(if is_muted {
                "audio-volume-muted-symbolic"
            } else {
                "audio-volume-high-symbolic"
            });
        }
    }

    fn update_duration_label(&self, seconds: i64) {
        if let Some(label) = self.imp().duration_label.borrow().as_ref() {
            label.set_label(&media_playback::format_mm_ss(seconds));
        }
    }
}
