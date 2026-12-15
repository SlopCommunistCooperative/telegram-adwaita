use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::gdk;
use gtk::glib;

use crate::services::media_playback;
use crate::services::media_playback::MediaKind;
use crate::services::media_playback::MediaPlaybackService;
use crate::services::media_playback::PlaybackSnapshot;
use crate::services::media_playback::PlaybackSubscription;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MediaPlayerBar {
        pub(super) subscription: RefCell<Option<PlaybackSubscription>>,
        pub(super) active_chat_id: Cell<Option<i64>>,
        pub(super) active_message_id: Cell<Option<i64>>,

        pub(super) revealer: gtk::Revealer,
        pub(super) play_pause_button: gtk::Button,
        pub(super) kind_icon: gtk::Image,
        pub(super) title_label: gtk::Label,
        pub(super) subtitle_label: gtk::Label,
        pub(super) time_label: gtk::Label,
        pub(super) speed_button: gtk::Button,
        pub(super) progress_bar: gtk::ProgressBar,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaPlayerBar {
        const NAME: &'static str = "PaplMediaPlayerBar";
        type Type = super::MediaPlayerBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for MediaPlayerBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("jump-to-message")
                    .param_types([i64::static_type(), i64::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
            self.obj().subscribe_service();
        }

        fn dispose(&self) {
            self.subscription.replace(None);
        }
    }

    impl WidgetImpl for MediaPlayerBar {}
    impl BinImpl for MediaPlayerBar {}
}

glib::wrapper! {
    pub(crate) struct MediaPlayerBar(ObjectSubclass<imp::MediaPlayerBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MediaPlayerBar {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaPlayerBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        imp.revealer
            .set_transition_type(gtk::RevealerTransitionType::SlideDown);
        imp.revealer.set_transition_duration(180);
        imp.revealer.set_reveal_child(false);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();

        imp.play_pause_button
            .set_icon_name("media-playback-start-symbolic");
        imp.play_pause_button.set_valign(gtk::Align::Center);
        imp.play_pause_button
            .set_tooltip_text(Some(&gettext("Play / Pause")));
        imp.play_pause_button.add_css_class("flat");
        imp.play_pause_button.add_css_class("circular");
        imp.play_pause_button.connect_clicked(|_| {
            MediaPlaybackService::global().toggle_play_pause();
        });

        let jump_button = gtk::Button::builder()
            .hexpand(true)
            .css_classes(["flat"])
            .tooltip_text(gettext("Jump to Message"))
            .build();

        let info_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .build();

        imp.kind_icon
            .set_icon_name(Some("audio-x-generic-symbolic"));
        imp.kind_icon.set_valign(gtk::Align::Center);
        imp.kind_icon.add_css_class("accent");

        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(1)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        imp.title_label.set_xalign(0.0);
        imp.title_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.title_label.set_single_line_mode(true);
        imp.title_label.add_css_class("caption-heading");

        imp.subtitle_label.set_xalign(0.0);
        imp.subtitle_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.subtitle_label.set_single_line_mode(true);
        imp.subtitle_label.add_css_class("caption");
        imp.subtitle_label.add_css_class("dim-label");

        text_box.append(&imp.title_label);
        text_box.append(&imp.subtitle_label);

        info_box.append(&imp.kind_icon);
        info_box.append(&text_box);
        jump_button.set_child(Some(&info_box));

        jump_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if let (Some(chat_id), Some(message_id)) = (
                    obj.imp().active_chat_id.get(),
                    obj.imp().active_message_id.get(),
                ) {
                    obj.emit_by_name::<()>("jump-to-message", &[&chat_id, &message_id]);
                }
            }
        ));

        imp.time_label.set_label("0:00");
        imp.time_label.set_valign(gtk::Align::Center);
        imp.time_label.add_css_class("caption");
        imp.time_label.add_css_class("dim-label");
        imp.time_label.add_css_class("numeric");

        imp.speed_button.set_label("1×");
        imp.speed_button.set_valign(gtk::Align::Center);
        imp.speed_button
            .set_tooltip_text(Some(&gettext("Playback Speed")));
        imp.speed_button.add_css_class("flat");
        imp.speed_button.add_css_class("caption");
        imp.speed_button.add_css_class("numeric");
        imp.speed_button.connect_clicked(|_| {
            MediaPlaybackService::global().cycle_playback_rate();
        });

        let close_button = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Stop Playback"))
            .css_classes(["flat", "circular"])
            .build();
        close_button.connect_clicked(|_| {
            MediaPlaybackService::global().stop();
        });

        row.append(&imp.play_pause_button);
        row.append(&jump_button);
        row.append(&imp.time_label);
        row.append(&imp.speed_button);
        row.append(&close_button);

        imp.progress_bar.set_hexpand(true);
        imp.progress_bar.set_fraction(0.0);
        imp.progress_bar.set_height_request(4);
        imp.progress_bar.add_css_class("osd");

        let seek_click = gtk::GestureClick::new();
        seek_click.set_button(gdk::BUTTON_PRIMARY);
        seek_click.connect_released(clone!(
            #[weak(rename_to = bar)]
            imp.progress_bar,
            move |gesture, _, x, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let width = bar.width() as f64;
                if width > 0.0 {
                    MediaPlaybackService::global().seek_fraction((x / width).clamp(0.0, 1.0));
                }
            }
        ));
        imp.progress_bar.add_controller(seek_click);

        outer.append(&row);
        outer.append(&imp.progress_bar);
        outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        imp.revealer.set_child(Some(&outer));
        self.set_child(Some(&imp.revealer));
    }

    fn subscribe_service(&self) {
        let service = MediaPlaybackService::global();
        self.apply_snapshot(&service.snapshot());

        let sub = service.subscribe(clone!(
            #[weak(rename_to = obj)]
            self,
            move |snapshot| {
                obj.apply_snapshot(snapshot);
            }
        ));
        self.imp().subscription.replace(Some(sub));
    }

    fn apply_snapshot(&self, snapshot: &PlaybackSnapshot) {
        let imp = self.imp();

        if !snapshot.should_show_bar() {
            imp.active_chat_id.set(None);
            imp.active_message_id.set(None);
            imp.revealer.set_reveal_child(false);
            return;
        }

        let Some(track) = snapshot.track.as_ref() else {
            imp.revealer.set_reveal_child(false);
            return;
        };

        imp.active_chat_id.set(Some(track.chat_id));
        imp.active_message_id.set(Some(track.message_id));

        imp.play_pause_button.set_icon_name(if snapshot.is_playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });

        let icon_name = match track.kind {
            MediaKind::VoiceNote => "audio-input-microphone-symbolic",
            MediaKind::Audio => "audio-x-generic-symbolic",
            MediaKind::VideoNote => "camera-video-symbolic",
        };
        imp.kind_icon.set_icon_name(Some(icon_name));

        imp.title_label.set_label(&track.title);
        if track.subtitle.is_empty() {
            imp.subtitle_label.set_visible(false);
        } else {
            imp.subtitle_label.set_label(&track.subtitle);
            imp.subtitle_label.set_visible(true);
        }

        let pos_secs = snapshot.position_secs();
        let dur_secs = snapshot.duration_secs();
        imp.time_label.set_label(&format!(
            "{} / {}",
            media_playback::format_mm_ss(pos_secs),
            media_playback::format_mm_ss(dur_secs)
        ));

        imp.speed_button
            .set_label(media_playback::format_playback_rate(snapshot.playback_rate));
        imp.progress_bar.set_fraction(snapshot.progress());
        imp.revealer.set_reveal_child(true);
    }

    /// Emitted when the user clicks the track title/subtitle in the bar: `(bar, chat_id, message_id)`.
    #[allow(dead_code)]
    pub(crate) fn connect_jump_to_message<F: Fn(&Self, i64, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("jump-to-message", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let chat_id = values[1].get::<i64>().unwrap();
            let message_id = values[2].get::<i64>().unwrap();
            f(&obj, chat_id, message_id);
            None
        })
    }
}
