use std::cell::RefCell;
use std::rc::Rc;

use gettextrs::gettext;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::strings;
use crate::utils;

pub(crate) const PLAYBACK_RATES: [f64; 3] = [1.0, 1.5, 2.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaKind {
    VoiceNote,
    Audio,
    VideoNote,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MediaTrack {
    pub kind: MediaKind,
    pub chat_id: i64,
    pub message_id: i64,
    pub title: String,
    pub subtitle: String,
    pub local_path: String,
    pub duration_secs: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaybackSnapshot {
    pub track: Option<MediaTrack>,
    pub is_playing: bool,
    pub position_us: i64,
    pub duration_us: i64,
    pub playback_rate: f64,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            track: None,
            is_playing: false,
            position_us: 0,
            duration_us: 0,
            playback_rate: 1.0,
        }
    }
}

impl PlaybackSnapshot {
    pub(crate) fn progress(&self) -> f64 {
        if self.duration_us > 0 {
            (self.position_us as f64 / self.duration_us as f64).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub(crate) fn position_secs(&self) -> i64 {
        (self.position_us / 1_000_000).max(0)
    }

    pub(crate) fn duration_secs(&self) -> i64 {
        if self.duration_us > 0 {
            self.duration_us / 1_000_000
        } else {
            self.track
                .as_ref()
                .map(|t| t.duration_secs.max(0))
                .unwrap_or(0)
        }
    }

    pub(crate) fn is_active_message(&self, chat_id: i64, message_id: i64) -> bool {
        self.track
            .as_ref()
            .map(|t| t.chat_id == chat_id && t.message_id == message_id)
            .unwrap_or(false)
    }

    /// The global top mini-player bar reveals for active voice notes and audio tracks.
    pub(crate) fn should_show_bar(&self) -> bool {
        matches!(
            self.track.as_ref().map(|t| t.kind),
            Some(MediaKind::VoiceNote | MediaKind::Audio)
        )
    }
}

pub(crate) fn next_playback_rate(current: f64) -> f64 {
    for (idx, &rate) in PLAYBACK_RATES.iter().enumerate() {
        if (current - rate).abs() < 0.05 {
            return PLAYBACK_RATES[(idx + 1) % PLAYBACK_RATES.len()];
        }
    }
    PLAYBACK_RATES[0]
}

pub(crate) fn format_playback_rate(rate: f64) -> &'static str {
    if (rate - 1.5).abs() < 0.05 {
        "1.5×"
    } else if (rate - 2.0).abs() < 0.05 {
        "2×"
    } else {
        "1×"
    }
}

pub(crate) fn format_mm_ss(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let mins = seconds / 60;
    let secs = seconds % 60;
    format!("{mins}:{secs:02}")
}

/// Pure state machine for single-active media playback (fully unit-testable without GTK).
#[derive(Debug, Clone)]
pub(crate) struct PlaybackState {
    track: Option<MediaTrack>,
    is_playing: bool,
    position_us: i64,
    duration_us: i64,
    playback_rate: f64,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            track: None,
            is_playing: false,
            position_us: 0,
            duration_us: 0,
            playback_rate: 1.0,
        }
    }
}

impl PlaybackState {
    pub(crate) fn start_track(&mut self, track: MediaTrack) -> Option<MediaTrack> {
        let prev = self.track.take();
        let dur_us = track.duration_secs.max(0).saturating_mul(1_000_000);
        self.track = Some(track);
        self.is_playing = true;
        self.position_us = 0;
        self.duration_us = dur_us;
        prev
    }

    pub(crate) fn set_playing(&mut self, playing: bool) {
        if self.track.is_some() {
            self.is_playing = playing;
        } else {
            self.is_playing = false;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn toggle_play_pause(&mut self) -> Option<bool> {
        if self.track.is_some() {
            self.is_playing = !self.is_playing;
            Some(self.is_playing)
        } else {
            None
        }
    }

    pub(crate) fn update_progress(&mut self, position_us: i64, duration_us: i64) {
        if self.track.is_none() {
            return;
        }
        self.position_us = position_us.max(0);
        if duration_us > 0 {
            self.duration_us = duration_us;
        }
    }

    pub(crate) fn seek_fraction(&mut self, fraction: f64) -> Option<i64> {
        if self.track.is_none() || self.duration_us <= 0 {
            return None;
        }
        let clamped = fraction.clamp(0.0, 1.0);
        let target = (clamped * self.duration_us as f64) as i64;
        self.position_us = target;
        Some(target)
    }

    pub(crate) fn cycle_rate(&mut self) -> f64 {
        self.playback_rate = next_playback_rate(self.playback_rate);
        self.playback_rate
    }

    #[allow(dead_code)]
    pub(crate) fn playback_rate(&self) -> f64 {
        self.playback_rate
    }

    pub(crate) fn stop(&mut self) -> Option<MediaTrack> {
        self.is_playing = false;
        self.position_us = 0;
        self.duration_us = 0;
        self.track.take()
    }

    pub(crate) fn mark_ended(&mut self) -> Option<MediaTrack> {
        self.is_playing = false;
        self.position_us = 0;
        self.track.clone()
    }

    pub(crate) fn active_track(&self) -> Option<&MediaTrack> {
        self.track.as_ref()
    }

    pub(crate) fn snapshot(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            track: self.track.clone(),
            is_playing: self.is_playing,
            position_us: self.position_us,
            duration_us: self.duration_us,
            playback_rate: self.playback_rate,
        }
    }
}

type ListenerCallback = Rc<dyn Fn(&PlaybackSnapshot)>;
type AutoAdvanceFn = dyn Fn(&MediaTrack) -> bool;
type AutoAdvanceCallback = Rc<AutoAdvanceFn>;

struct ServiceInner {
    state: PlaybackState,
    media_file: Option<gtk::MediaFile>,
    media_generation: u64,
    external_pause: Option<Rc<dyn Fn()>>,
    active_chat: Option<glib::WeakRef<model::Chat>>,
    auto_advance_cb: Option<AutoAdvanceCallback>,
    listeners: Vec<(u64, ListenerCallback)>,
    next_listener_id: u64,
}

impl Default for ServiceInner {
    fn default() -> Self {
        Self {
            state: PlaybackState::default(),
            media_file: None,
            media_generation: 0,
            external_pause: None,
            active_chat: None,
            auto_advance_cb: None,
            listeners: Vec::new(),
            next_listener_id: 1,
        }
    }
}

/// RAII handle that unsubscribes a listener from [`MediaPlaybackService`] on drop.
pub(crate) struct PlaybackSubscription {
    id: u64,
    service: MediaPlaybackService,
}

impl std::fmt::Debug for PlaybackSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybackSubscription")
            .field("id", &self.id)
            .finish()
    }
}

impl Drop for PlaybackSubscription {
    fn drop(&mut self) {
        self.service.unsubscribe(self.id);
    }
}

/// Global GTK main-thread singleton coordinating audio, voice note, and video note playback.
#[derive(Clone)]
pub(crate) struct MediaPlaybackService {
    inner: Rc<RefCell<ServiceInner>>,
}

thread_local! {
    static GLOBAL_SERVICE: MediaPlaybackService = MediaPlaybackService {
        inner: Rc::new(RefCell::new(ServiceInner::default())),
    };
}

impl MediaPlaybackService {
    pub(crate) fn global() -> Self {
        GLOBAL_SERVICE.with(Clone::clone)
    }

    pub(crate) fn snapshot(&self) -> PlaybackSnapshot {
        self.inner.borrow().state.snapshot()
    }

    #[allow(dead_code)]
    pub(crate) fn playback_rate(&self) -> f64 {
        self.inner.borrow().state.playback_rate()
    }

    pub(crate) fn subscribe<F>(&self, callback: F) -> PlaybackSubscription
    where
        F: Fn(&PlaybackSnapshot) + 'static,
    {
        let id = {
            let mut inner = self.inner.borrow_mut();
            let id = inner.next_listener_id;
            inner.next_listener_id = inner.next_listener_id.wrapping_add(1);
            inner.listeners.push((id, Rc::new(callback)));
            id
        };
        PlaybackSubscription {
            id,
            service: self.clone(),
        }
    }

    fn unsubscribe(&self, id: u64) {
        self.inner
            .borrow_mut()
            .listeners
            .retain(|(entry_id, _)| *entry_id != id);
    }

    fn notify_listeners(&self) {
        let (snapshot, listeners) = {
            let inner = self.inner.borrow();
            let snap = inner.state.snapshot();
            let list: Vec<ListenerCallback> =
                inner.listeners.iter().map(|(_, cb)| cb.clone()).collect();
            (snap, list)
        };
        for cb in listeners {
            cb(&snapshot);
        }
    }

    /// Starts (or resumes) playback of a VoiceNote or Audio track using the shared `gtk::MediaFile`.
    /// Automatically pauses any previously active voice note, audio, or video note.
    pub(crate) fn play_audio_track(&self, track: MediaTrack, chat: Option<&model::Chat>) {
        // If this exact message is already loaded in our managed MediaFile, resume or restart it.
        let existing_same = {
            let inner = self.inner.borrow();
            inner
                .state
                .active_track()
                .map(|t| t.chat_id == track.chat_id && t.message_id == track.message_id)
                .unwrap_or(false)
                && inner.media_file.is_some()
        };

        if existing_same {
            let media = self.inner.borrow().media_file.clone();
            if let Some(media) = media {
                if media.is_ended() {
                    media.seek(0);
                }
                if !media.is_playing() {
                    media.play();
                }
                self.inner.borrow_mut().state.set_playing(true);
                self.notify_listeners();
                return;
            }
        }

        let (prev_media, prev_external, gen, rate) = {
            let mut inner = self.inner.borrow_mut();
            let prev_media = inner.media_file.take();
            let prev_external = inner.external_pause.take();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            let gen = inner.media_generation;
            inner.state.start_track(track.clone());
            inner.active_chat = chat.map(|c| {
                let weak = glib::WeakRef::new();
                weak.set(Some(c));
                weak
            });
            let rate = inner.state.playback_rate();
            (prev_media, prev_external, gen, rate)
        };

        if let Some(prev) = prev_media {
            prev.pause();
            prev.clear();
        }
        if let Some(pause_cb) = prev_external {
            pause_cb();
        }

        let media = gtk::MediaFile::for_filename(&track.local_path);
        media.set_loop(false);
        apply_media_rate(&media, rate);

        {
            let service = self.clone();
            media.connect_playing_notify(move |media| {
                let matches = service.inner.borrow().media_generation == gen;
                if !matches {
                    return;
                }
                service
                    .inner
                    .borrow_mut()
                    .state
                    .set_playing(media.is_playing());
                service.notify_listeners();
            });
        }

        {
            let service = self.clone();
            media.connect_timestamp_notify(move |media| {
                let matches = service.inner.borrow().media_generation == gen;
                if !matches {
                    return;
                }
                service
                    .inner
                    .borrow_mut()
                    .state
                    .update_progress(media.timestamp(), media.duration());
                service.notify_listeners();
            });
        }

        {
            let service = self.clone();
            media.connect_duration_notify(move |media| {
                let matches = service.inner.borrow().media_generation == gen;
                if !matches {
                    return;
                }
                service
                    .inner
                    .borrow_mut()
                    .state
                    .update_progress(media.timestamp(), media.duration());
                service.notify_listeners();
            });
        }

        {
            let service = self.clone();
            media.connect_ended_notify(move |media| {
                if !media.is_ended() {
                    return;
                }
                let finished = {
                    let mut inner = service.inner.borrow_mut();
                    if inner.media_generation != gen {
                        return;
                    }
                    inner.state.mark_ended()
                };
                service.notify_listeners();
                if let Some(finished_track) = finished {
                    service.handle_natural_end(finished_track, gen);
                }
            });
        }

        {
            let service = self.clone();
            media.connect_error_notify(move |media| {
                if let Some(err) = media.error() {
                    let matches = service.inner.borrow().media_generation == gen;
                    if matches {
                        log::warn!("Media playback error: {err}");
                        service.inner.borrow_mut().state.set_playing(false);
                        service.notify_listeners();
                    }
                }
            });
        }

        {
            let mut inner = self.inner.borrow_mut();
            if inner.media_generation != gen {
                drop(inner);
                media.clear();
                return;
            }
            inner.media_file = Some(media.clone());
        }

        media.play();
        self.notify_listeners();
    }

    /// Registers an externally-owned player (such as `MessageVideoNote`, which renders video
    /// directly onto its own `GtkPicture`). Automatically pauses any active audio/voice/video note.
    pub(crate) fn register_external_playback<F>(&self, track: MediaTrack, pause_cb: F)
    where
        F: Fn() + 'static,
    {
        let (prev_media, prev_external) = {
            let mut inner = self.inner.borrow_mut();
            let prev_media = inner.media_file.take();
            let prev_external = inner.external_pause.take();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            inner.active_chat = None;
            inner.state.start_track(track);
            inner.external_pause = Some(Rc::new(pause_cb));
            (prev_media, prev_external)
        };

        if let Some(prev) = prev_media {
            prev.pause();
            prev.clear();
        }
        if let Some(cb) = prev_external {
            cb();
        }

        self.notify_listeners();
    }

    /// Updates state when an externally-owned player (e.g. `MessageVideoNote`) pauses.
    pub(crate) fn notify_external_paused(&self, chat_id: i64, message_id: i64) {
        let changed = {
            let mut inner = self.inner.borrow_mut();
            if inner
                .state
                .active_track()
                .map(|t| t.chat_id == chat_id && t.message_id == message_id)
                .unwrap_or(false)
            {
                inner.state.set_playing(false);
                true
            } else {
                false
            }
        };
        if changed {
            self.notify_listeners();
        }
    }

    /// Clears state when an externally-owned player (e.g. `MessageVideoNote`) ends or unmaps.
    pub(crate) fn notify_external_stopped(&self, chat_id: i64, message_id: i64) {
        let changed = {
            let mut inner = self.inner.borrow_mut();
            if inner
                .state
                .active_track()
                .map(|t| t.chat_id == chat_id && t.message_id == message_id)
                .unwrap_or(false)
            {
                inner.external_pause = None;
                inner.state.stop();
                true
            } else {
                false
            }
        };
        if changed {
            self.notify_listeners();
        }
    }

    pub(crate) fn toggle_play_pause(&self) {
        let media = self.inner.borrow().media_file.clone();
        if let Some(media) = media {
            if media.is_playing() {
                media.pause();
                self.inner.borrow_mut().state.set_playing(false);
            } else {
                if media.is_ended() {
                    media.seek(0);
                }
                media.play();
                self.inner.borrow_mut().state.set_playing(true);
            }
            self.notify_listeners();
            return;
        }

        // If an external player is active and playing, pause it.
        let external_pause = {
            let mut inner = self.inner.borrow_mut();
            if inner.state.snapshot().is_playing {
                inner.state.set_playing(false);
                inner.external_pause.clone()
            } else {
                None
            }
        };
        if let Some(cb) = external_pause {
            cb();
            self.notify_listeners();
        }
    }

    pub(crate) fn pause(&self) {
        let (media, external_pause) = {
            let mut inner = self.inner.borrow_mut();
            inner.state.set_playing(false);
            (inner.media_file.clone(), inner.external_pause.clone())
        };
        if let Some(media) = media {
            media.pause();
        }
        if let Some(cb) = external_pause {
            cb();
        }
        self.notify_listeners();
    }

    pub(crate) fn seek_fraction(&self, fraction: f64) {
        let (media, target) = {
            let mut inner = self.inner.borrow_mut();
            let media = inner.media_file.clone();
            let mut target = inner.state.seek_fraction(fraction);
            if target.is_none() {
                if let Some(ref m) = media {
                    let dur = m.duration();
                    if dur > 0 {
                        let t = (fraction.clamp(0.0, 1.0) * dur as f64) as i64;
                        inner.state.update_progress(t, dur);
                        target = Some(t);
                    }
                }
            }
            (media, target)
        };

        if let (Some(media), Some(target_us)) = (media, target) {
            media.seek(target_us);
            self.notify_listeners();
        }
    }

    pub(crate) fn cycle_playback_rate(&self) -> f64 {
        let (rate, media) = {
            let mut inner = self.inner.borrow_mut();
            let rate = inner.state.cycle_rate();
            (rate, inner.media_file.clone())
        };
        if let Some(media) = media {
            apply_media_rate(&media, rate);
        }
        self.notify_listeners();
        rate
    }

    pub(crate) fn stop(&self) {
        let (prev_media, prev_external) = {
            let mut inner = self.inner.borrow_mut();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            inner.active_chat = None;
            inner.state.stop();
            (inner.media_file.take(), inner.external_pause.take())
        };

        if let Some(media) = prev_media {
            media.pause();
            media.clear();
        }
        if let Some(cb) = prev_external {
            cb();
        }
        self.notify_listeners();
    }

    /// Optional custom sequential auto-advance callback.
    /// If it returns `true`, the default TDLib local-history lookup is skipped.
    #[allow(dead_code)]
    pub(crate) fn set_auto_advance_callback(
        &self,
        cb: Option<Box<AutoAdvanceFn>>,
    ) {
        self.inner.borrow_mut().auto_advance_cb = cb.map(Rc::from);
    }

    fn handle_natural_end(&self, finished: MediaTrack, expected_gen: u64) {
        if !matches!(finished.kind, MediaKind::VoiceNote | MediaKind::Audio) {
            return;
        }

        let (custom_cb, chat) = {
            let inner = self.inner.borrow();
            (
                inner.auto_advance_cb.clone(),
                inner.active_chat.as_ref().and_then(|w| w.upgrade()),
            )
        };

        if let Some(cb) = custom_cb {
            if cb(&finished) {
                return;
            }
        }

        let Some(chat) = chat else {
            return;
        };

        let service = self.clone();
        let target_kind = finished.kind;
        let chat_id = finished.chat_id;
        let finished_msg_id = finished.message_id;
        let client_id = chat.session_().client_().id();

        utils::spawn(async move {
            let result = tdlib::functions::get_chat_history(
                chat_id,
                finished_msg_id,
                -2,
                3,
                true,
                client_id,
            )
            .await;

            // Abort auto-advance if the user already started/stopped something else.
            if service.inner.borrow().media_generation != expected_gen {
                return;
            }

            let Ok(tdlib::enums::Messages::Messages(data)) = result else {
                return;
            };

            // Pick the immediate next message chronologically (smallest id > finished_msg_id).
            let next_td_msg = data
                .messages
                .into_iter()
                .flatten()
                .filter(|m| m.id > finished_msg_id)
                .min_by_key(|m| m.id);

            let Some(next_td_msg) = next_td_msg else {
                return;
            };

            let next_msg = model::Message::new(&chat, next_td_msg);
            if let Some(next_track) = track_from_downloaded_message(&next_msg, target_kind) {
                service.play_audio_track(next_track, Some(&chat));
            }
        });
    }
}

fn apply_media_rate(media: &gtk::MediaFile, rate: f64) {
    if media.find_property("rate").is_some() {
        media.set_property("rate", rate);
    }
}

fn track_from_downloaded_message(
    message: &model::Message,
    expected_kind: MediaKind,
) -> Option<MediaTrack> {
    let chat_id = message.chat_().id();
    let message_id = message.id();

    match (expected_kind, message.content().0) {
        (MediaKind::VoiceNote, tdlib::enums::MessageContent::MessageVoiceNote(data)) => {
            let file = data.voice_note.voice;
            if !file.local.is_downloading_completed || file.local.path.is_empty() {
                return None;
            }
            let sender = strings::message_sender(&message.sender(), true);
            Some(MediaTrack {
                kind: MediaKind::VoiceNote,
                chat_id,
                message_id,
                title: sender,
                subtitle: gettext("Voice Message"),
                local_path: file.local.path,
                duration_secs: data.voice_note.duration as i64,
            })
        }
        (MediaKind::Audio, tdlib::enums::MessageContent::MessageAudio(data)) => {
            let audio = data.audio;
            let file = audio.audio;
            if !file.local.is_downloading_completed || file.local.path.is_empty() {
                return None;
            }
            let title = if !audio.title.is_empty() {
                audio.title
            } else if !audio.file_name.is_empty() {
                audio.file_name
            } else {
                gettext("Audio")
            };
            let subtitle = if !audio.performer.is_empty() {
                audio.performer
            } else {
                strings::message_sender(&message.sender(), true)
            };
            Some(MediaTrack {
                kind: MediaKind::Audio,
                chat_id,
                message_id,
                title,
                subtitle,
                local_path: file.local.path,
                duration_secs: audio.duration as i64,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(kind: MediaKind, chat_id: i64, message_id: i64, duration_secs: i64) -> MediaTrack {
        MediaTrack {
            kind,
            chat_id,
            message_id,
            title: format!("Track {message_id}"),
            subtitle: "Subtitle".to_string(),
            local_path: format!("/tmp/sample_{message_id}.ogg"),
            duration_secs,
        }
    }

    #[test]
    fn single_active_exclusivity_replaces_previous_track() {
        let mut state = PlaybackState::default();
        assert!(state.snapshot().track.is_none());
        assert!(!state.snapshot().should_show_bar());

        let first = sample_track(MediaKind::VoiceNote, 100, 1, 12);
        let prev = state.start_track(first.clone());
        assert!(prev.is_none());
        let snap1 = state.snapshot();
        assert!(snap1.is_playing);
        assert!(snap1.is_active_message(100, 1));
        assert!(snap1.should_show_bar());
        assert_eq!(snap1.duration_secs(), 12);

        // Starting a second item supersedes the first cleanly.
        let second = sample_track(MediaKind::Audio, 200, 2, 180);
        let replaced = state.start_track(second.clone());
        assert_eq!(replaced, Some(first));
        let snap2 = state.snapshot();
        assert!(snap2.is_playing);
        assert!(!snap2.is_active_message(100, 1));
        assert!(snap2.is_active_message(200, 2));
        assert_eq!(snap2.position_us, 0);
        assert_eq!(snap2.duration_secs(), 180);

        // Video notes supersede audio and hide the top audio bar.
        let third = sample_track(MediaKind::VideoNote, 200, 3, 25);
        let replaced2 = state.start_track(third);
        assert_eq!(replaced2, Some(second));
        let snap3 = state.snapshot();
        assert!(snap3.is_active_message(200, 3));
        assert!(!snap3.should_show_bar());
    }

    #[test]
    fn speed_cycling_wraps_1x_1_5x_2x_1x() {
        let mut state = PlaybackState::default();
        assert_eq!(state.playback_rate(), 1.0);
        assert_eq!(format_playback_rate(state.playback_rate()), "1×");

        assert_eq!(state.cycle_rate(), 1.5);
        assert_eq!(format_playback_rate(state.playback_rate()), "1.5×");

        assert_eq!(state.cycle_rate(), 2.0);
        assert_eq!(format_playback_rate(state.playback_rate()), "2×");

        assert_eq!(state.cycle_rate(), 1.0);
        assert_eq!(format_playback_rate(state.playback_rate()), "1×");
    }

    #[test]
    fn stop_and_reset_transitions_clear_active_track_and_preserve_rate() {
        let mut state = PlaybackState::default();
        state.cycle_rate(); // 1.5x

        let track = sample_track(MediaKind::VoiceNote, 10, 42, 30);
        state.start_track(track.clone());
        state.update_progress(15_000_000, 30_000_000);
        assert!((state.snapshot().progress() - 0.5).abs() < 1e-6);

        assert_eq!(state.toggle_play_pause(), Some(false));
        assert!(!state.snapshot().is_playing);
        assert_eq!(state.toggle_play_pause(), Some(true));
        assert!(state.snapshot().is_playing);

        let seeked = state.seek_fraction(0.75);
        assert_eq!(seeked, Some(22_500_000));
        assert_eq!(state.snapshot().position_secs(), 22);

        let stopped = state.stop();
        assert_eq!(stopped, Some(track));
        let snap = state.snapshot();
        assert!(snap.track.is_none());
        assert!(!snap.is_playing);
        assert_eq!(snap.position_us, 0);
        assert_eq!(snap.duration_us, 0);
        assert!(!snap.should_show_bar());
        assert_eq!(snap.playback_rate, 1.5);
        assert_eq!(state.toggle_play_pause(), None);
    }

    #[test]
    fn service_single_active_external_pause_and_listeners() {
        use std::cell::Cell;

        let service = MediaPlaybackService {
            inner: Rc::new(RefCell::new(ServiceInner::default())),
        };

        let notifications = Rc::new(Cell::new(0usize));
        let notifications_clone = notifications.clone();
        let _sub = service.subscribe(move |_| {
            notifications_clone.set(notifications_clone.get() + 1);
        });

        let paused_first = Rc::new(Cell::new(false));
        let paused_first_clone = paused_first.clone();
        service.register_external_playback(
            sample_track(MediaKind::VideoNote, 1, 10, 15),
            move || paused_first_clone.set(true),
        );
        assert!(!paused_first.get());
        assert!(service.snapshot().is_active_message(1, 10));

        // Registering a second external item must pause the first automatically.
        let paused_second = Rc::new(Cell::new(false));
        let paused_second_clone = paused_second.clone();
        service.register_external_playback(
            sample_track(MediaKind::VideoNote, 1, 11, 20),
            move || paused_second_clone.set(true),
        );
        assert!(paused_first.get());
        assert!(!paused_second.get());
        assert!(service.snapshot().is_active_message(1, 11));

        // Cycling speed notifies listeners.
        assert_eq!(service.cycle_playback_rate(), 1.5);
        assert_eq!(service.playback_rate(), 1.5);

        // Stopping pauses the second item and resets active state.
        service.stop();
        assert!(paused_second.get());
        assert!(service.snapshot().track.is_none());
        assert!(notifications.get() >= 4);
    }
}
