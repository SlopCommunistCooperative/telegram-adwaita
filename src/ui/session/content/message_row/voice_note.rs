use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const WAVEFORM_BARS: usize = 40;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageVoiceNote {
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) displayed_file_id: Cell<i32>,
        pub(super) load_generation: Cell<u64>,
        pub(super) is_downloading: Cell<bool>,
        pub(super) duration_secs: Cell<i64>,
        pub(super) progress: Cell<f64>,
        pub(super) local_path: RefCell<Option<String>>,
        pub(super) media_file: RefCell<Option<gtk::MediaFile>>,
        pub(super) waveform_bars: RefCell<Vec<f64>>,

        pub(super) message_bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) play_button: RefCell<Option<gtk::Button>>,
        pub(super) spinner: RefCell<Option<adw::Spinner>>,
        pub(super) waveform_area: RefCell<Option<gtk::DrawingArea>>,
        pub(super) duration_label: RefCell<Option<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVoiceNote {
        const NAME: &'static str = "PaplMessageVoiceNote";
        type Type = super::MessageVoiceNote;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("messagevoicenote");
        }
    }

    impl ObjectImpl for MessageVoiceNote {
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

    impl WidgetImpl for MessageVoiceNote {
        fn unmap(&self) {
            self.parent_unmap();
            self.obj().clear_media();
            self.obj().update_controls_state();
        }
    }

    impl ui::MessageBaseImpl for MessageVoiceNote {}
}

glib::wrapper! {
    pub(crate) struct MessageVoiceNote(ObjectSubclass<imp::MessageVoiceNote>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVoiceNote {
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

impl MessageVoiceNote {
    pub(crate) fn pause_media(&self) {
        let media = self.imp().media_file.borrow().clone();
        if let Some(media) = media {
            media.pause();
        }
        self.update_controls_state();
    }

    fn clear_media(&self) {
        if let Some(media) = self.imp().media_file.take() {
            media.pause();
            media.clear();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble = glib::Object::new::<ui::MessageBubble>();
        bubble.add_css_class("voice-note");
        bubble.set_parent(self);

        let root_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(2)
            .margin_end(2)
            .build();

        let play_overlay = gtk::Overlay::new();
        let play_button = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .width_request(40)
            .height_request(40)
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Play / Pause Voice Message"))
            .build();
        play_button.add_css_class("circular");
        play_button.add_css_class("suggested-action");
        play_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_play_pause()
        ));

        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(24)
            .height_request(24)
            .visible(false)
            .build();

        play_overlay.set_child(Some(&play_button));
        play_overlay.add_overlay(&spinner);

        let right_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        let waveform_area = gtk::DrawingArea::builder()
            .content_width(180)
            .content_height(28)
            .hexpand(true)
            .build();

        waveform_area.set_draw_func(clone!(
            #[weak(rename_to = obj)]
            self,
            move |area, cr, width, height| {
                obj.draw_waveform(area, cr, width, height);
            }
        ));

        let scrub_click = gtk::GestureClick::new();
        scrub_click.set_button(gdk::BUTTON_PRIMARY);
        scrub_click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            waveform_area,
            move |gesture, _, x, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let width = waveform_area.width() as f64;
                if width > 0.0 {
                    obj.seek_to_fraction((x / width).clamp(0.0, 1.0));
                }
            }
        ));
        waveform_area.add_controller(scrub_click);

        let duration_label = gtk::Label::builder()
            .label("0:00")
            .xalign(0.0)
            .build();
        duration_label.add_css_class("caption");
        duration_label.add_css_class("dim-label");
        duration_label.add_css_class("numeric");

        right_box.append(&waveform_area);
        right_box.append(&duration_label);

        root_box.append(&play_overlay);
        root_box.append(&right_box);

        bubble.set_prefix(Some(root_box.upcast_ref()));

        imp.message_bubble.replace(Some(bubble));
        imp.play_button.replace(Some(play_button));
        imp.spinner.replace(Some(spinner));
        imp.waveform_area.replace(Some(waveform_area));
        imp.duration_label.replace(Some(duration_label));
    }

    fn update_content(&self, message: &model::Message) {
        let imp = self.imp();
        let tdlib::enums::MessageContent::MessageVoiceNote(data) = message.content().0 else {
            return;
        };

        let caption_markup = utils::parse_formatted_text(data.caption);
        if let Some(bubble) = imp.message_bubble.borrow().as_ref() {
            bubble.set_label(caption_markup);
        }

        let bars = decode_waveform_bars(&data.voice_note.waveform, WAVEFORM_BARS);
        imp.waveform_bars.replace(bars);

        let duration_secs = data.voice_note.duration as i64;
        imp.duration_secs.set(duration_secs);

        let file = data.voice_note.voice;
        let file_id = file.id;
        let ready_path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
            Some(file.local.path.clone())
        } else {
            None
        };

        if file_id != 0 && imp.displayed_file_id.get() == file_id && imp.media_file.borrow().is_some()
        {
            self.update_controls_state();
            if let Some(area) = imp.waveform_area.borrow().as_ref() {
                area.queue_draw();
            }
            return;
        }

        self.clear_media();
        imp.displayed_file_id.set(file_id);
        imp.is_downloading.set(false);
        imp.progress.set(0.0);
        imp.local_path.replace(ready_path);
        imp.load_generation
            .set(imp.load_generation.get().wrapping_add(1));

        self.update_time_label(0, duration_secs);
        self.update_controls_state();
        if let Some(area) = imp.waveform_area.borrow().as_ref() {
            area.queue_draw();
        }
    }

    fn toggle_play_pause(&self) {
        let imp = self.imp();
        let media = imp.media_file.borrow().clone();
        if let Some(media) = media {
            if media.is_playing() {
                media.pause();
            } else {
                media.play();
            }
            self.update_controls_state();
            return;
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
        let gen = imp.load_generation.get();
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
                        if imp.load_generation.get() == gen {
                            imp.is_downloading.set(false);
                            imp.local_path.replace(Some(file.local.path.clone()));
                            obj.load_and_play(&file.local.path);
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to download voice note: {e:?}");
                        let imp = obj.imp();
                        if imp.load_generation.get() == gen {
                            imp.is_downloading.set(false);
                            obj.update_controls_state();
                        }
                    }
                }
            }
        ));
    }

    fn load_and_play(&self, path: &str) {
        let imp = self.imp();
        let media = gtk::MediaFile::for_filename(path);
        media.set_loop(false);

        media.connect_playing_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.update_controls_state();
            }
        ));

        media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let dur = media.duration();
                let pos = media.timestamp();
                let frac = if dur > 0 {
                    (pos as f64 / dur as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                obj.imp().progress.set(frac);
                let dur_secs = if dur > 0 {
                    dur / 1_000_000
                } else {
                    obj.imp().duration_secs.get()
                };
                obj.update_time_label(pos / 1_000_000, dur_secs);
                if let Some(area) = obj.imp().waveform_area.borrow().as_ref() {
                    area.queue_draw();
                }
            }
        ));

        media.connect_ended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if media.is_ended() {
                    obj.imp().progress.set(0.0);
                    let dur_secs = obj.imp().duration_secs.get();
                    obj.update_time_label(0, dur_secs);
                    obj.update_controls_state();
                    if let Some(area) = obj.imp().waveform_area.borrow().as_ref() {
                        area.queue_draw();
                    }
                }
            }
        ));

        imp.media_file.replace(Some(media.clone()));
        media.play();
        self.update_controls_state();
    }

    fn seek_to_fraction(&self, fraction: f64) {
        let imp = self.imp();
        let media = imp.media_file.borrow().clone();
        if let Some(media) = media {
            let dur = media.duration();
            if dur > 0 {
                let target = (fraction * dur as f64) as i64;
                media.seek(target);
                imp.progress.set(fraction);
                if let Some(area) = imp.waveform_area.borrow().as_ref() {
                    area.queue_draw();
                }
            }
        } else {
            self.toggle_play_pause();
        }
    }

    fn update_controls_state(&self) {
        let imp = self.imp();
        let is_downloading = imp.is_downloading.get();
        let is_playing = imp
            .media_file
            .borrow()
            .as_ref()
            .map(|m| m.is_playing())
            .unwrap_or(false);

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

    fn update_time_label(&self, pos_secs: i64, total_secs: i64) {
        let label_text = if pos_secs > 0 {
            format!("{} / {}", format_mm_ss(pos_secs), format_mm_ss(total_secs))
        } else {
            format_mm_ss(total_secs)
        };
        if let Some(label) = self.imp().duration_label.borrow().as_ref() {
            label.set_label(&label_text);
        }
    }

    fn draw_waveform(
        &self,
        area: &gtk::DrawingArea,
        cr: &gtk::cairo::Context,
        width: i32,
        height: i32,
    ) {
        let bars = self.imp().waveform_bars.borrow().clone();
        if bars.is_empty() || width <= 0 || height <= 0 {
            return;
        }

        let w = width as f64;
        let h = height as f64;
        let count = bars.len() as f64;
        let step = w / count;
        let bar_w = (step * 0.62).clamp(2.0, 4.0);
        let progress = self.imp().progress.get().clamp(0.0, 1.0);

        let accent = adw::StyleManager::default().accent_color().to_rgba();
        let base_color = area.color();

        for (i, &amp) in bars.iter().enumerate() {
            let x = i as f64 * step + (step - bar_w) * 0.5;
            let bar_h = (amp.clamp(0.12, 1.0) * (h - 4.0)).max(3.0);
            let y = (h - bar_h) * 0.5;
            let bar_pos = (i as f64 + 0.5) / count;

            if bar_pos <= progress && progress > 0.0 {
                cr.set_source_rgba(
                    accent.red() as f64,
                    accent.green() as f64,
                    accent.blue() as f64,
                    0.95,
                );
            } else {
                cr.set_source_rgba(
                    base_color.red() as f64,
                    base_color.green() as f64,
                    base_color.blue() as f64,
                    0.35,
                );
            }

            let radius = bar_w * 0.5;
            rounded_rect(cr, x, y, bar_w, bar_h, radius);
            let _ = cr.fill();
        }
    }
}

fn rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 1.5 * pi);
    cr.close_path();
}

/// Unpacks TDLib's base64-encoded 5-bit packed waveform into normalized `[0.0, 1.0]` bars.
fn decode_waveform_bars(base64_waveform: &str, target_bars: usize) -> Vec<f64> {
    if target_bars == 0 {
        return Vec::new();
    }
    if base64_waveform.is_empty() {
        return vec![0.25; target_bars];
    }

    let bytes = glib::base64_decode(base64_waveform);
    let sample_count = (bytes.len() * 8) / 5;
    if sample_count == 0 {
        return vec![0.25; target_bars];
    }

    let mut samples = Vec::with_capacity(sample_count);
    for i in 0..sample_count {
        let bit_offset = i * 5;
        let byte_idx = bit_offset / 8;
        let bit_in_byte = bit_offset % 8;
        let lo = bytes[byte_idx] as u16;
        let hi = bytes.get(byte_idx + 1).copied().unwrap_or(0) as u16;
        let word = lo | (hi << 8);
        let val = ((word >> bit_in_byte) & 0x1F) as f64 / 31.0;
        samples.push(val);
    }

    let mut resampled = Vec::with_capacity(target_bars);
    for b in 0..target_bars {
        let start = (b * samples.len()) / target_bars;
        let end = (((b + 1) * samples.len()) / target_bars).max(start + 1).min(samples.len());
        let peak = samples[start..end]
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);
        resampled.push(peak.max(0.12));
    }
    resampled
}

fn format_mm_ss(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let mins = seconds / 60;
    let secs = seconds % 60;
    format!("{mins}:{secs:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_5bit_waveform_and_resamples() {
        // Two 5-bit samples: 31 (0b11111) and 15 (0b01111) -> bits: 11111 | 01111 << 5 = 0x01FF (10 bits -> 2 bytes: 0xFF, 0x01)
        let encoded = glib::base64_encode(&[0xFF, 0x01]);
        let bars = decode_waveform_bars(&encoded, 4);
        assert_eq!(bars.len(), 4);
        assert!((bars[0] - 1.0).abs() < 0.05);
        assert!((bars[2] - (15.0 / 31.0)).abs() < 0.05);
    }

    #[test]
    fn empty_waveform_returns_fallback_bars() {
        let bars = decode_waveform_bars("", 16);
        assert_eq!(bars.len(), 16);
        assert!(bars.iter().all(|&v| v > 0.0 && v <= 1.0));
    }
}
