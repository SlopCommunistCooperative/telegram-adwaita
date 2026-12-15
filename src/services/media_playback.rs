use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use gettextrs::gettext;
use gst::prelude::*;
use gtk::glib;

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

    #[cfg(feature = "showcase")]
    pub(crate) fn apply_snapshot(&mut self, snapshot: PlaybackSnapshot) {
        self.track = snapshot.track;
        self.is_playing = snapshot.is_playing;
        self.position_us = snapshot.position_us.max(0);
        self.duration_us = snapshot.duration_us.max(0);
        self.playback_rate = snapshot.playback_rate;
    }
}

const AUDIO_POSITION_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug)]
enum AudioCommand {
    Load {
        generation: u64,
        uri: String,
        rate: f64,
        autoplay: bool,
    },
    Play {
        generation: u64,
    },
    Pause {
        generation: u64,
    },
    Seek {
        generation: u64,
        position_us: i64,
    },
    SetRate {
        generation: u64,
        rate: f64,
    },
    Stop {
        generation: u64,
    },
}

impl AudioCommand {
    fn replaces_source(&self) -> bool {
        matches!(self, Self::Load { .. } | Self::Stop { .. })
    }
}

fn compact_audio_commands(queue: &mut Vec<AudioCommand>) {
    if let Some(last) = queue.iter().rposition(AudioCommand::replaces_source) {
        queue.drain(..last);
    }
}

#[derive(Debug)]
enum AudioEvent {
    Progress {
        generation: u64,
        position_us: i64,
        duration_us: i64,
    },
    Ended {
        generation: u64,
    },
    Error {
        generation: u64,
        message: String,
    },
}

struct AudioEngine {
    commands: mpsc::Sender<AudioCommand>,
}

impl AudioEngine {
    fn send(&self, cmd: AudioCommand) {
        let _ = self.commands.send(cmd);
    }
}

fn make_audio_pipeline() -> Result<gst::Element, String> {
    gst::init().map_err(|e| format!("Failed to initialize GStreamer: {e}"))?;

    let pipeline = gst::ElementFactory::make("playbin3")
        .build()
        .or_else(|_| gst::ElementFactory::make("playbin").build())
        .map_err(|e| format!("Failed to create playbin pipeline: {e}"))?;

    if let Ok(fakesink) = gst::ElementFactory::make("fakesink").build() {
        pipeline.set_property("video-sink", &fakesink);
    }

    #[cfg(test)]
    if let Ok(sink) = gst::ElementFactory::make("fakesink")
        .property("sync", true)
        .build()
    {
        pipeline.set_property("audio-sink", &sink);
    }

    Ok(pipeline)
}

fn seek_with_rate(pipeline: &gst::Element, position_us: i64, rate: f64) -> bool {
    let pos = gst::ClockTime::from_useconds(position_us.max(0) as u64);
    pipeline
        .seek(
            rate,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            pos,
            gst::SeekType::None,
            gst::ClockTime::NONE,
        )
        .is_ok()
}

fn run_audio_worker(
    commands: mpsc::Receiver<AudioCommand>,
    events: async_channel::Sender<AudioEvent>,
) {
    let pipeline = match make_audio_pipeline() {
        Ok(p) => p,
        Err(message) => {
            log::error!("{message}");
            let _ = events.send_blocking(AudioEvent::Error {
                generation: 0,
                message,
            });
            return;
        }
    };

    let loaded_gen = Arc::new(AtomicU64::new(0));
    if let Some(bus) = pipeline.bus() {
        bus.set_sync_handler(glib::clone!(
            #[strong]
            events,
            #[strong]
            loaded_gen,
            move |_, message| {
                use gst::MessageView;
                match message.view() {
                    MessageView::Eos(_) => {
                        let _ = events.try_send(AudioEvent::Ended {
                            generation: loaded_gen.load(Ordering::Acquire),
                        });
                    }
                    MessageView::Error(err) => {
                        let _ = events.try_send(AudioEvent::Error {
                            generation: loaded_gen.load(Ordering::Acquire),
                            message: format!("{} ({:?})", err.error(), err.debug()),
                        });
                    }
                    _ => {}
                }
                gst::BusSyncReply::Drop
            }
        ));
    }

    let retries_failed_source = gst::version() < (1, 28, 0, 0)
        && pipeline
            .factory()
            .is_some_and(|factory| factory.name() == "playbin3");
    let mut start_failed = false;
    let mut queue: Vec<AudioCommand> = Vec::new();
    let mut active_gen: u64 = 0;
    let mut playing = false;
    let mut prerolled = false;
    let mut current_rate = 1.0_f64;
    let mut rate_pending = false;

    loop {
        if queue.is_empty() {
            let cmd = if playing {
                match commands.recv_timeout(AUDIO_POSITION_INTERVAL) {
                    Ok(cmd) => cmd,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let dur_us = pipeline
                            .query_duration::<gst::ClockTime>()
                            .map(|d| d.useconds() as i64)
                            .unwrap_or(0);
                        let pos_opt = pipeline
                            .query_position::<gst::ClockTime>()
                            .map(|p| p.useconds() as i64);

                        if !prerolled && dur_us > 0 {
                            prerolled = true;
                        }
                        if prerolled && rate_pending {
                            let pos = pos_opt.unwrap_or(0);
                            if seek_with_rate(&pipeline, pos, current_rate) {
                                rate_pending = false;
                            }
                        }
                        if let Some(pos_us) = pos_opt {
                            let _ = events.send_blocking(AudioEvent::Progress {
                                generation: active_gen,
                                position_us: pos_us,
                                duration_us: dur_us,
                            });
                        } else if dur_us > 0 {
                            let _ = events.send_blocking(AudioEvent::Progress {
                                generation: active_gen,
                                position_us: 0,
                                duration_us: dur_us,
                            });
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match commands.recv() {
                    Ok(cmd) => cmd,
                    Err(_) => break,
                }
            };
            queue.push(cmd);
        }

        queue.extend(commands.try_iter());
        compact_audio_commands(&mut queue);

        for cmd in std::mem::take(&mut queue) {
            match cmd {
                AudioCommand::Load {
                    generation,
                    uri,
                    rate,
                    autoplay,
                } => {
                    let _ = pipeline.set_state(gst::State::Null);
                    playing = false;
                    prerolled = false;

                    if retries_failed_source && start_failed {
                        pipeline.set_property("uri", &uri);
                        let _ = pipeline.set_state(gst::State::Paused);
                        let _ = pipeline.set_state(gst::State::Null);
                    }

                    active_gen = generation;
                    current_rate = rate;
                    rate_pending = (rate - 1.0).abs() >= 0.05;
                    loaded_gen.store(generation, Ordering::Release);
                    pipeline.set_property("uri", &uri);

                    let target = if autoplay {
                        gst::State::Playing
                    } else {
                        gst::State::Paused
                    };
                    start_failed = pipeline.set_state(target).is_err();
                    if start_failed {
                        let _ = events.send_blocking(AudioEvent::Error {
                            generation,
                            message: format!("Failed to start audio playback for {uri}"),
                        });
                    } else {
                        playing = autoplay;
                    }
                }
                AudioCommand::Play { generation } if generation == active_gen => {
                    if pipeline.set_state(gst::State::Playing).is_ok() {
                        playing = true;
                    }
                }
                AudioCommand::Pause { generation } if generation == active_gen => {
                    let _ = pipeline.set_state(gst::State::Paused);
                    playing = false;
                }
                AudioCommand::Seek {
                    generation,
                    position_us,
                } if generation == active_gen => {
                    let _ = seek_with_rate(&pipeline, position_us, current_rate);
                    let dur_us = pipeline
                        .query_duration::<gst::ClockTime>()
                        .map(|d| d.useconds() as i64)
                        .unwrap_or(0);
                    let _ = events.send_blocking(AudioEvent::Progress {
                        generation,
                        position_us: position_us.max(0),
                        duration_us: dur_us,
                    });
                }
                AudioCommand::SetRate { generation, rate } if generation == active_gen => {
                    current_rate = rate;
                    let pos_us = pipeline
                        .query_position::<gst::ClockTime>()
                        .map(|p| p.useconds() as i64)
                        .unwrap_or(0);
                    rate_pending = !seek_with_rate(&pipeline, pos_us, rate);
                }
                AudioCommand::Stop { generation } => {
                    let _ = pipeline.set_state(gst::State::Null);
                    playing = false;
                    prerolled = false;
                    rate_pending = false;
                    active_gen = generation;
                    loaded_gen.store(generation, Ordering::Release);
                }
                _ => {}
            }
        }
    }

    let _ = pipeline.set_state(gst::State::Null);
}

type ListenerCallback = Rc<dyn Fn(&PlaybackSnapshot)>;
type AutoAdvanceFn = dyn Fn(&MediaTrack) -> bool;
type AutoAdvanceCallback = Rc<AutoAdvanceFn>;

#[derive(Default)]
struct ServiceInner {
    state: PlaybackState,
    engine: Option<AudioEngine>,
    loaded_track_active: bool,
    is_ended: bool,
    media_generation: u64,
    external_pause: Option<Rc<dyn Fn()>>,
    active_chat: Option<glib::WeakRef<model::Chat>>,
    auto_advance_cb: Option<AutoAdvanceCallback>,
    listeners: Vec<(u64, ListenerCallback)>,
    next_listener_id: u64,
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

    fn ensure_engine(&self, inner: &mut ServiceInner) -> bool {
        if inner.engine.is_some() {
            return true;
        }

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = async_channel::unbounded();

        let spawned = std::thread::Builder::new()
            .name("telegram-adwaita-audio".into())
            .spawn(move || run_audio_worker(cmd_rx, evt_tx));
        if let Err(err) = spawned {
            log::error!("Failed to spawn audio playback worker: {err}");
            return false;
        }

        let service = self.clone();
        utils::spawn(async move {
            while let Ok(event) = evt_rx.recv().await {
                service.handle_audio_event(event);
            }
        });

        inner.engine = Some(AudioEngine { commands: cmd_tx });
        true
    }

    fn handle_audio_event(&self, event: AudioEvent) {
        match event {
            AudioEvent::Progress {
                generation,
                position_us,
                duration_us,
            } => {
                let updated = {
                    let mut inner = self.inner.borrow_mut();
                    if inner.media_generation != generation
                        || !inner.loaded_track_active
                        || inner.is_ended
                    {
                        false
                    } else {
                        inner.state.update_progress(position_us, duration_us);
                        true
                    }
                };
                if updated {
                    self.notify_listeners();
                }
            }
            AudioEvent::Ended { generation } => {
                let finished = {
                    let mut inner = self.inner.borrow_mut();
                    if inner.media_generation != generation || !inner.loaded_track_active {
                        return;
                    }
                    inner.is_ended = true;
                    if let Some(engine) = inner.engine.as_ref() {
                        engine.send(AudioCommand::Pause { generation });
                    }
                    inner.state.mark_ended()
                };
                self.notify_listeners();
                if let Some(finished_track) = finished {
                    self.handle_natural_end(finished_track, generation);
                }
            }
            AudioEvent::Error {
                generation,
                message,
            } => {
                let changed = {
                    let mut inner = self.inner.borrow_mut();
                    if generation != 0
                        && (inner.media_generation != generation || !inner.loaded_track_active)
                    {
                        false
                    } else {
                        log::warn!("Media playback error: {message}");
                        inner.state.set_playing(false);
                        true
                    }
                };
                if changed {
                    self.notify_listeners();
                }
            }
        }
    }

    /// Starts (or resumes) playback of a VoiceNote or Audio track on the off-main-thread
    /// GStreamer audio engine. Automatically pauses any previously active voice note, audio, or video note.
    pub(crate) fn play_audio_track(&self, track: MediaTrack, chat: Option<&model::Chat>) {
        let resume_cmds = {
            let mut inner = self.inner.borrow_mut();
            let existing_same = inner.loaded_track_active
                && inner
                    .state
                    .active_track()
                    .is_some_and(|t| t.chat_id == track.chat_id && t.message_id == track.message_id)
                && inner.engine.is_some();

            if existing_same {
                let gen = inner.media_generation;
                let was_ended = inner.is_ended;
                let was_playing = inner.state.snapshot().is_playing;
                inner.is_ended = false;
                inner.state.set_playing(true);
                if let Some(engine) = inner.engine.as_ref() {
                    if was_ended {
                        engine.send(AudioCommand::Seek {
                            generation: gen,
                            position_us: 0,
                        });
                    }
                    if !was_playing || was_ended {
                        engine.send(AudioCommand::Play { generation: gen });
                    }
                }
                true
            } else {
                false
            }
        };

        if resume_cmds {
            self.notify_listeners();
            return;
        }

        let uri = match glib::filename_to_uri(&track.local_path, None) {
            Ok(uri) => uri.to_string(),
            Err(err) => {
                log::warn!("Invalid audio path '{}': {err}", track.local_path);
                return;
            }
        };

        let prev_external = {
            let mut inner = self.inner.borrow_mut();
            let prev_external = inner.external_pause.take();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            let gen = inner.media_generation;
            inner.state.start_track(track);
            inner.loaded_track_active = true;
            inner.is_ended = false;
            inner.active_chat = chat.map(|c| {
                let weak = glib::WeakRef::new();
                weak.set(Some(c));
                weak
            });
            let rate = inner.state.playback_rate();
            if self.ensure_engine(&mut inner) {
                if let Some(engine) = inner.engine.as_ref() {
                    engine.send(AudioCommand::Load {
                        generation: gen,
                        uri,
                        rate,
                        autoplay: true,
                    });
                }
            } else {
                inner.loaded_track_active = false;
                inner.state.set_playing(false);
            }
            prev_external
        };

        if let Some(pause_cb) = prev_external {
            pause_cb();
        }
        self.notify_listeners();
    }

    /// Registers an externally-owned player (such as `MessageVideoNote`, which renders video
    /// directly onto its own `GtkPicture`). Automatically pauses any active audio/voice/video note.
    pub(crate) fn register_external_playback<F>(&self, track: MediaTrack, pause_cb: F)
    where
        F: Fn() + 'static,
    {
        let prev_external = {
            let mut inner = self.inner.borrow_mut();
            let prev_external = inner.external_pause.take();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            let gen = inner.media_generation;
            inner.loaded_track_active = false;
            inner.is_ended = false;
            inner.active_chat = None;
            inner.state.start_track(track);
            inner.external_pause = Some(Rc::new(pause_cb));
            if let Some(engine) = inner.engine.as_ref() {
                engine.send(AudioCommand::Stop { generation: gen });
            }
            prev_external
        };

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
        let handled_internal = {
            let mut inner = self.inner.borrow_mut();
            if inner.loaded_track_active {
                let gen = inner.media_generation;
                if inner.state.snapshot().is_playing {
                    inner.state.set_playing(false);
                    if let Some(engine) = inner.engine.as_ref() {
                        engine.send(AudioCommand::Pause { generation: gen });
                    }
                } else {
                    let was_ended = inner.is_ended;
                    inner.is_ended = false;
                    inner.state.set_playing(true);
                    if let Some(engine) = inner.engine.as_ref() {
                        if was_ended {
                            engine.send(AudioCommand::Seek {
                                generation: gen,
                                position_us: 0,
                            });
                        }
                        engine.send(AudioCommand::Play { generation: gen });
                    }
                }
                true
            } else {
                false
            }
        };
        if handled_internal {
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
        let external_pause = {
            let mut inner = self.inner.borrow_mut();
            inner.state.set_playing(false);
            if inner.loaded_track_active {
                let gen = inner.media_generation;
                if let Some(engine) = inner.engine.as_ref() {
                    engine.send(AudioCommand::Pause { generation: gen });
                }
            }
            inner.external_pause.clone()
        };
        if let Some(cb) = external_pause {
            cb();
        }
        self.notify_listeners();
    }

    /// Sets a silent deterministic playback snapshot for `--capture-showcase`
    /// so `MediaPlayerBar` and `MessageVoiceNote` render live progress without
    /// opening system audio devices.
    #[cfg(feature = "showcase")]
    pub(crate) fn set_showcase_snapshot(&self, snapshot: PlaybackSnapshot) {
        let prev_external = {
            let mut inner = self.inner.borrow_mut();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            let gen = inner.media_generation;
            inner.loaded_track_active = false;
            inner.is_ended = false;
            inner.active_chat = None;
            inner.state.apply_snapshot(snapshot);
            if let Some(engine) = inner.engine.as_ref() {
                engine.send(AudioCommand::Stop { generation: gen });
            }
            inner.external_pause.take()
        };
        if let Some(cb) = prev_external {
            cb();
        }
        self.notify_listeners();
    }

    pub(crate) fn seek_fraction(&self, fraction: f64) {
        let seeked = {
            let mut inner = self.inner.borrow_mut();
            if !inner.loaded_track_active {
                false
            } else if let Some(target_us) = inner.state.seek_fraction(fraction) {
                let gen = inner.media_generation;
                inner.is_ended = false;
                if let Some(engine) = inner.engine.as_ref() {
                    engine.send(AudioCommand::Seek {
                        generation: gen,
                        position_us: target_us,
                    });
                }
                true
            } else {
                false
            }
        };

        if seeked {
            self.notify_listeners();
        }
    }

    pub(crate) fn cycle_playback_rate(&self) -> f64 {
        let rate = {
            let mut inner = self.inner.borrow_mut();
            let rate = inner.state.cycle_rate();
            if inner.loaded_track_active {
                let gen = inner.media_generation;
                if let Some(engine) = inner.engine.as_ref() {
                    engine.send(AudioCommand::SetRate {
                        generation: gen,
                        rate,
                    });
                }
            }
            rate
        };
        self.notify_listeners();
        rate
    }

    pub(crate) fn stop(&self) {
        let prev_external = {
            let mut inner = self.inner.borrow_mut();
            inner.media_generation = inner.media_generation.wrapping_add(1);
            let gen = inner.media_generation;
            inner.loaded_track_active = false;
            inner.is_ended = false;
            inner.active_chat = None;
            inner.state.stop();
            if let Some(engine) = inner.engine.as_ref() {
                engine.send(AudioCommand::Stop { generation: gen });
            }
            inner.external_pause.take()
        };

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
        let Some(chat) = chat.session().and_then(|s| s.try_chat(finished.chat_id)) else {
            return;
        };

        let service = self.clone();
        let target_kind = finished.kind;
        let finished_msg_id = finished.message_id;

        utils::spawn(async move {
            let Ok(messages) = chat.get_chat_history(0, 100).await else {
                return;
            };

            // Abort auto-advance if the user already started/stopped something else.
            if service.inner.borrow().media_generation != expected_gen {
                return;
            }

            // Pick the immediate next message chronologically (smallest id > finished_msg_id).
            let next_msg = messages
                .into_iter()
                .filter(|m| m.id() > finished_msg_id)
                .min_by_key(|m| m.id());

            let Some(next_msg) = next_msg else {
                return;
            };

            if let Some(next_track) = track_from_downloaded_message(&next_msg, target_kind) {
                service.play_audio_track(next_track, Some(&chat));
            }
        });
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

    #[test]
    fn compact_audio_commands_drops_superseded_before_last_source_change() {
        let mut queue = vec![
            AudioCommand::Load {
                generation: 1,
                uri: "file:///a.ogg".into(),
                rate: 1.0,
                autoplay: true,
            },
            AudioCommand::Play { generation: 1 },
            AudioCommand::Seek {
                generation: 1,
                position_us: 500_000,
            },
            AudioCommand::Load {
                generation: 2,
                uri: "file:///b.ogg".into(),
                rate: 1.5,
                autoplay: true,
            },
            AudioCommand::SetRate {
                generation: 2,
                rate: 2.0,
            },
        ];
        compact_audio_commands(&mut queue);
        assert_eq!(queue.len(), 2);
        assert!(matches!(queue[0], AudioCommand::Load { generation: 2, .. }));
        assert!(matches!(queue[1], AudioCommand::SetRate { generation: 2, .. }));
    }
}
