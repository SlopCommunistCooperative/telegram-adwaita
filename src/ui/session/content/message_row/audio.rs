use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::pango;
use gtk::subclass::prelude::*;

use crate::services::media_playback;
use crate::services::media_playback::MediaKind;
use crate::services::media_playback::MediaPlaybackService;
use crate::services::media_playback::MediaTrack;
use crate::services::media_playback::PlaybackSnapshot;
use crate::services::media_playback::PlaybackSubscription;
use crate::model;
use crate::strings;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const AUDIO_COVER_MAX_SIZE: u32 = 144;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageAudio {
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) playback_sub: RefCell<Option<PlaybackSubscription>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) audio_generation: Cell<u64>,
        pub(super) cover_generation: Cell<u64>,
        pub(super) is_downloading: Cell<bool>,
        pub(super) updating_scale: Cell<bool>,
        pub(super) duration_secs: Cell<i64>,
        pub(super) file_size: Cell<i64>,
        pub(super) track_title: RefCell<String>,
        pub(super) track_subtitle: RefCell<String>,
        pub(super) local_path: RefCell<Option<String>>,

        pub(super) message_bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) cover_picture: RefCell<Option<gtk::Picture>>,
        pub(super) play_button: RefCell<Option<gtk::Button>>,
        pub(super) spinner: RefCell<Option<adw::Spinner>>,
        pub(super) title_label: RefCell<Option<gtk::Label>>,
        pub(super) performer_label: RefCell<Option<gtk::Label>>,
        pub(super) progress_scale: RefCell<Option<gtk::Scale>>,
        pub(super) duration_label: RefCell<Option<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageAudio {
        const NAME: &'static str = "PaplMessageAudio";
        type Type = super::MessageAudio;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("messageaudio");
        }
    }

    impl ObjectImpl for MessageAudio {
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
            self.obj().build_ui();
        }

        fn dispose(&self) {
            self.playback_sub.replace(None);
            if let (Some(message), Some(handler_id)) =
                (self.message.upgrade(), self.handler_id.take())
            {
                message.disconnect(handler_id);
            }
        }
    }

    impl WidgetImpl for MessageAudio {
        fn map(&self) {
            self.parent_map();
            self.obj().ensure_subscribed();
            self.obj().sync_from_service();
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.playback_sub.replace(None);
        }
    }

    impl ui::MessageBaseImpl for MessageAudio {}
}

glib::wrapper! {
    pub(crate) struct MessageAudio(ObjectSubclass<imp::MessageAudio>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageAudio {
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
        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            bubble.update_from_message(message, false);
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

impl MessageAudio {
    /// Pauses playback, disconnects signal handlers, and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        self.pause_media();
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) = (imp.message.upgrade(), imp.handler_id.take()) {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    /// Detaches widget playback listeners when recycled/unbound.
    /// Audio playback itself continues in `MediaPlaybackService` so the top mini-player stays active.
    pub(crate) fn pause_media(&self) {
        self.imp().playback_sub.replace(None);
    }

    fn ensure_subscribed(&self) {
        let imp = self.imp();
        if imp.playback_sub.borrow().is_some() {
            return;
        }
        let sub = MediaPlaybackService::global().subscribe(clone!(
            #[weak(rename_to = obj)]
            self,
            move |snapshot| {
                obj.apply_snapshot(snapshot);
            }
        ));
        imp.playback_sub.replace(Some(sub));
    }

    fn sync_from_service(&self) {
        let snapshot = MediaPlaybackService::global().snapshot();
        self.apply_snapshot(&snapshot);
    }

    fn message_ids(&self) -> Option<(i64, i64)> {
        let message = self.imp().message.upgrade()?;
        Some((message.chat_().id(), message.id()))
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble = glib::Object::new::<ui::MessageBubble>();
        bubble.add_css_class("audio");
        bubble.set_parent(self);

        let outer_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(4)
            .margin_bottom(2)
            .margin_start(2)
            .margin_end(2)
            .build();

        let top_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .build();

        let cover_overlay = gtk::Overlay::builder()
            .width_request(48)
            .height_request(48)
            .valign(gtk::Align::Center)
            .overflow(gtk::Overflow::Hidden)
            .build();
        cover_overlay.add_css_class("card");

        let cover_picture = gtk::Picture::builder()
            .width_request(48)
            .height_request(48)
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .build();

        let play_button = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .width_request(36)
            .height_request(36)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Play / Pause Audio"))
            .build();
        play_button.add_css_class("circular");
        play_button.add_css_class("osd");
        play_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_play_pause()
        ));

        let spinner = adw::Spinner::builder()
            .width_request(24)
            .height_request(24)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();

        cover_overlay.set_child(Some(&cover_picture));
        cover_overlay.add_overlay(&play_button);
        cover_overlay.add_overlay(&spinner);

        let meta_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        let title_label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(28)
            .build();
        title_label.add_css_class("heading");

        let performer_label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(28)
            .build();
        performer_label.add_css_class("caption");
        performer_label.add_css_class("dim-label");

        let duration_label = gtk::Label::builder()
            .label("0:00")
            .xalign(0.0)
            .build();
        duration_label.add_css_class("caption");
        duration_label.add_css_class("dim-label");
        duration_label.add_css_class("numeric");

        meta_box.append(&title_label);
        meta_box.append(&performer_label);
        meta_box.append(&duration_label);

        top_row.append(&cover_overlay);
        top_row.append(&meta_box);

        let progress_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        progress_scale.set_draw_value(false);
        progress_scale.set_hexpand(true);
        progress_scale.set_sensitive(false);
        progress_scale.connect_value_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |scale| {
                let imp = obj.imp();
                if imp.updating_scale.get() {
                    return;
                }
                let service = MediaPlaybackService::global();
                if let Some((chat_id, message_id)) = obj.message_ids() {
                    if service.snapshot().is_active_message(chat_id, message_id) {
                        service.seek_fraction(scale.value().clamp(0.0, 1.0));
                    }
                }
            }
        ));

        outer_box.append(&top_row);
        outer_box.append(&progress_scale);

        bubble.set_prefix(Some(outer_box.upcast_ref()));

        imp.message_bubble.replace(Some(bubble));
        imp.cover_picture.replace(Some(cover_picture));
        imp.play_button.replace(Some(play_button));
        imp.spinner.replace(Some(spinner));
        imp.title_label.replace(Some(title_label));
        imp.performer_label.replace(Some(performer_label));
        imp.progress_scale.replace(Some(progress_scale));
        imp.duration_label.replace(Some(duration_label));
    }

    fn update_content(&self, message: &model::Message) {
        let imp = self.imp();
        let tdlib::enums::MessageContent::MessageAudio(data) = message.content().0 else {
            return;
        };

        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            bubble.set_label(message.formatted_markup());
        }

        let audio = data.audio;
        let session = message.chat_().session_();

        let title = if !audio.title.is_empty() {
            audio.title.clone()
        } else if !audio.file_name.is_empty() {
            audio.file_name.clone()
        } else {
            gettext("Audio")
        };
        imp.track_title.replace(title.clone());
        if let Some(label) = imp.title_label.borrow().as_ref() {
            label.set_label(&title);
        }

        let subtitle = if !audio.performer.is_empty() {
            audio.performer.clone()
        } else {
            strings::message_sender(&message.sender(), true)
        };
        imp.track_subtitle.replace(subtitle);

        if let Some(label) = imp.performer_label.borrow().as_ref() {
            if audio.performer.is_empty() {
                label.set_visible(false);
            } else {
                label.set_label(&audio.performer);
                label.set_visible(true);
            }
        }

        let duration_secs = audio.duration as i64;
        let file_size = audio.audio.size.max(audio.audio.expected_size);
        imp.duration_secs.set(duration_secs);
        imp.file_size.set(file_size);

        let cover_thumb = audio
            .album_cover_thumbnail
            .or_else(|| audio.external_album_covers.into_iter().next());
        self.load_album_cover(audio.album_cover_minithumbnail, cover_thumb, &session);

        let file = audio.audio;
        let file_id = file.id;
        let ready_path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
            Some(file.local.path.clone())
        } else {
            None
        };

        if file_id != 0 && imp.displayed_file_id.get() == file_id {
            if ready_path.is_some() {
                imp.local_path.replace(ready_path);
            }
            self.sync_from_service();
            return;
        }

        imp.displayed_file_id.set(file_id);
        imp.is_downloading.set(false);
        imp.local_path.replace(ready_path);
        imp.audio_generation
            .set(imp.audio_generation.get().wrapping_add(1));

        if self.is_mapped() {
            self.ensure_subscribed();
        }
        self.sync_from_service();
    }

    fn load_album_cover(
        &self,
        minithumbnail: Option<tdlib::types::Minithumbnail>,
        thumbnail: Option<tdlib::types::Thumbnail>,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        let cover_gen = imp.cover_generation.get().wrapping_add(1);
        imp.cover_generation.set(cover_gen);

        if let Some(ref thumb) = thumbnail {
            let is_img = matches!(
                thumb.format,
                tdlib::enums::ThumbnailFormat::Jpeg
                    | tdlib::enums::ThumbnailFormat::Png
                    | tdlib::enums::ThumbnailFormat::Webp
            );
            if is_img {
                if let Some(tex) =
                    texture_cache::get_cached_file(thumb.file.id, AUDIO_COVER_MAX_SIZE)
                {
                    if let Some(pic) = imp.cover_picture.borrow().as_ref() {
                        pic.set_paintable(Some(&tex));
                    }
                    return;
                }
            }
        }

        let minithumb = minithumbnail
            .as_ref()
            .and_then(|m| texture_cache::get_cached_minithumbnail(&m.data));
        if let Some(pic) = imp.cover_picture.borrow().as_ref() {
            pic.set_paintable(minithumb.as_ref());
        }
        if minithumb.is_none() {
            if let Some(mini) = minithumbnail {
                if !mini.data.is_empty() {
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            if let Some(tex) =
                                texture_cache::load_minithumbnail_async(mini.data).await
                            {
                                let imp = obj.imp();
                                if imp.cover_generation.get() == cover_gen {
                                    if let Some(pic) = imp.cover_picture.borrow().as_ref() {
                                        if pic.paintable().is_none() {
                                            pic.set_paintable(Some(&tex));
                                        }
                                    }
                                }
                            }
                        }
                    ));
                }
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
                        AUDIO_COVER_MAX_SIZE,
                    )
                    .await
                    {
                        if obj.imp().cover_generation.get() == cover_gen {
                            if let Some(pic) = obj.imp().cover_picture.borrow().as_ref() {
                                pic.set_paintable(Some(&tex));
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
                        if obj.imp().cover_generation.get() != cover_gen {
                            return;
                        }
                        if let Some(tex) = texture_cache::load_file_texture(
                            thumb_file_id,
                            file.local.path,
                            AUDIO_COVER_MAX_SIZE,
                        )
                        .await
                        {
                            if obj.imp().cover_generation.get() == cover_gen {
                                if let Some(pic) = obj.imp().cover_picture.borrow().as_ref() {
                                    pic.set_paintable(Some(&tex));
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
        let service = MediaPlaybackService::global();

        if let Some((chat_id, message_id)) = self.message_ids() {
            if service.snapshot().is_active_message(chat_id, message_id) {
                service.toggle_play_pause();
                return;
            }
        }

        if imp.is_downloading.get() {
            return;
        }

        let local_path = imp.local_path.borrow().clone();
        if let Some(path) = local_path {
            self.play_via_service(path);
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
        let gen = imp.audio_generation.get();
        imp.is_downloading.set(true);
        self.sync_from_service();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                match session.download_file(file_id).await {
                    Ok(file) => {
                        let imp = obj.imp();
                        if imp.audio_generation.get() == gen {
                            imp.is_downloading.set(false);
                            imp.local_path.replace(Some(file.local.path.clone()));
                            obj.play_via_service(file.local.path);
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to download audio: {e:?}");
                        let imp = obj.imp();
                        if imp.audio_generation.get() == gen {
                            imp.is_downloading.set(false);
                            obj.sync_from_service();
                        }
                    }
                }
            }
        ));
    }

    fn play_via_service(&self, path: String) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        self.ensure_subscribed();

        let chat = message.chat_();
        let track = MediaTrack {
            kind: MediaKind::Audio,
            chat_id: chat.id(),
            message_id: message.id(),
            title: imp.track_title.borrow().clone(),
            subtitle: imp.track_subtitle.borrow().clone(),
            local_path: path,
            duration_secs: imp.duration_secs.get(),
        };

        MediaPlaybackService::global().play_audio_track(track, Some(&chat));
    }

    fn apply_snapshot(&self, snapshot: &PlaybackSnapshot) {
        let imp = self.imp();
        let is_active = self
            .message_ids()
            .map(|(cid, mid)| snapshot.is_active_message(cid, mid))
            .unwrap_or(false);
        let is_playing = is_active && snapshot.is_playing;
        let is_downloading = imp.is_downloading.get();

        if is_active {
            self.set_scale_value(snapshot.progress(), true);
            if let Some(label) = imp.duration_label.borrow().as_ref() {
                label.set_label(&format!(
                    "{} / {}",
                    media_playback::format_mm_ss(snapshot.position_secs()),
                    media_playback::format_mm_ss(snapshot.duration_secs())
                ));
            }
        } else {
            self.set_scale_value(0.0, false);
            self.update_idle_duration_label();
        }

        if let Some(spinner) = imp.spinner.borrow().as_ref() {
            spinner.set_visible(is_downloading);
        }
        if let Some(btn) = imp.play_button.borrow().as_ref() {
            btn.set_sensitive(!is_downloading);
            btn.set_icon_name(if is_playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
        }
    }

    fn set_scale_value(&self, value: f64, sensitive: bool) {
        let imp = self.imp();
        if let Some(scale) = imp.progress_scale.borrow().as_ref() {
            imp.updating_scale.set(true);
            scale.set_value(value.clamp(0.0, 1.0));
            scale.set_sensitive(sensitive);
            imp.updating_scale.set(false);
        }
    }

    fn update_idle_duration_label(&self) {
        let imp = self.imp();
        let dur_str = media_playback::format_mm_ss(imp.duration_secs.get());
        let size = imp.file_size.get();
        let text = if size > 0 {
            format!("{dur_str} • {}", glib::format_size(size as u64))
        } else {
            dur_str
        };
        if let Some(label) = imp.duration_label.borrow().as_ref() {
            label.set_label(&text);
        }
    }
}
