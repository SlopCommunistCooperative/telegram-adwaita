use std::time::Duration;

use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::can_send_voice_notes;
use super::ChatActionBar;
use super::ChatActionBarState;
use crate::services::media_playback;
use crate::services::media_playback::MediaPlaybackService;
use crate::services::voice_recorder::VoiceRecorder;
use crate::utils;

impl ChatActionBar {
    pub(super) fn stop_recording_timer(&self) {
        if let Some(source_id) = self.imp().recording_timer_source.take() {
            source_id.remove();
        }
    }

    pub(super) async fn start_voice_recording(&self) {
        let imp = self.imp();
        if imp.recording_busy.get() || imp.voice_recorder.borrow().is_some() {
            return;
        }

        let Some(chat) = self.chat() else {
            return;
        };
        if !can_send_voice_notes(&chat) {
            return;
        }

        let target_chat_id = chat.id();
        imp.recording_busy.set(true);
        imp.record_voice_button.set_sensitive(false);

        // Pause any playing audio/voice/video note before opening the microphone.
        MediaPlaybackService::global().pause();

        let started = gio::spawn_blocking(VoiceRecorder::start).await;
        imp.recording_busy.set(false);
        imp.record_voice_button.set_sensitive(true);

        // If chat changed while starting the recorder, discard cleanly.
        if self.chat().map(|c| c.id()) != Some(target_chat_id) {
            if let Ok(Ok(recorder)) = started {
                gio::spawn_blocking(move || recorder.cancel());
            }
            return;
        }

        match started {
            Ok(Ok(recorder)) => {
                imp.voice_recorder.replace(Some(recorder));
                imp.recording_pulse_phase.set(0.0);
                imp.recording_level.set(0.0);
                imp.recording_ticks.set(0);
                imp.recording_timer_label.set_label("0:00");
                imp.cancel_recording_button.set_sensitive(true);
                imp.send_recording_button.set_sensitive(true);
                imp.action_bar_stack.set_visible_child_name("recording");

                self.send_recording_chat_action(tdlib::enums::ChatAction::RecordingVoiceNote);

                let source_id = glib::timeout_add_local(
                    Duration::from_millis(120),
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            let imp = obj.imp();
                            let Some((elapsed, level)) = imp
                                .voice_recorder
                                .borrow()
                                .as_ref()
                                .map(|r| (r.elapsed_secs(), r.latest_level()))
                            else {
                                return glib::ControlFlow::Break;
                            };

                            imp.recording_timer_label
                                .set_label(&media_playback::format_mm_ss(elapsed as i64));
                            imp.recording_pulse_phase
                                .set(imp.recording_pulse_phase.get() + 0.45);
                            imp.recording_level.set(level);
                            imp.recording_dot.queue_draw();

                            let ticks = imp.recording_ticks.get().wrapping_add(1);
                            imp.recording_ticks.set(ticks);
                            // Refresh TDLib "recording voice note" indicator every ~4 seconds.
                            if ticks % 34 == 0 {
                                obj.send_recording_chat_action(
                                    tdlib::enums::ChatAction::RecordingVoiceNote,
                                );
                            }

                            glib::ControlFlow::Continue
                        }
                    ),
                );
                imp.recording_timer_source.replace(Some(source_id));
            }
            Ok(Err(e)) => {
                log::warn!("Failed to start voice recording: {e}");
                utils::show_toast(self, gettext("Could not start microphone recording"));
            }
            Err(e) => {
                log::warn!("Voice recorder task failed: {e:?}");
                utils::show_toast(self, gettext("Could not start microphone recording"));
            }
        }
    }

    pub(super) fn cancel_voice_recording(&self) {
        let imp = self.imp();
        self.stop_recording_timer();
        let recorder = imp.voice_recorder.take();
        let had_recorder = recorder.is_some();
        if let Some(recorder) = recorder {
            gio::spawn_blocking(move || recorder.cancel());
        }
        imp.recording_busy.set(false);
        if had_recorder {
            self.send_recording_chat_action(tdlib::enums::ChatAction::Cancel);
        }
        self.update_stack_page();
    }

    pub(super) async fn send_voice_recording(&self) {
        let imp = self.imp();
        if imp.recording_busy.get() {
            return;
        }
        let Some(recorder) = imp.voice_recorder.take() else {
            self.update_stack_page();
            return;
        };

        let Some(chat) = self.chat() else {
            gio::spawn_blocking(move || recorder.cancel());
            self.update_stack_page();
            return;
        };
        let target_chat_id = chat.id();
        let target_topic_id = imp.topic_id.borrow().clone();
        let target_reply_to = self.current_reply_to();

        self.stop_recording_timer();
        imp.recording_busy.set(true);
        imp.cancel_recording_button.set_sensitive(false);
        imp.send_recording_button.set_sensitive(false);

        let result = gio::spawn_blocking(move || recorder.stop()).await;

        imp.recording_busy.set(false);
        imp.cancel_recording_button.set_sensitive(true);
        imp.send_recording_button.set_sensitive(true);

        match result {
            Ok(Ok(recorded)) => {
                let content = tdlib::enums::InputMessageContent::InputMessageVoiceNote(
                    tdlib::types::InputMessageVoiceNote {
                        voice_note: tdlib::enums::InputFile::Local(
                            tdlib::types::InputFileLocal {
                                path: recorded.path.to_string_lossy().into_owned(),
                            },
                        ),
                        duration: recorded.duration_secs,
                        waveform: recorded.waveform_base64,
                        caption: None,
                        self_destruct_type: None,
                    },
                );

                if let Err(e) = chat
                    .send_message(target_topic_id.clone(), target_reply_to, content)
                    .await
                {
                    log::warn!("Error sending voice note: {e:?}");
                    utils::show_toast(self, gettext("Failed to send voice message"));
                } else if self.chat().map(|c| c.id()) == Some(target_chat_id)
                    && *imp.topic_id.borrow() == target_topic_id
                {
                    if matches!(imp.state.get(), ChatActionBarState::Replying(_)) {
                        self.set_state(ChatActionBarState::Composing);
                    }
                    self.emit_message_sent();
                }
            }
            Ok(Err(e)) => {
                log::warn!("Voice recording failed to finalize: {e}");
                utils::show_toast(self, gettext("Recording was too short or empty"));
            }
            Err(e) => {
                log::warn!("Voice recording stop task failed: {e:?}");
                utils::show_toast(self, gettext("Failed to finalize voice recording"));
            }
        }

        self.update_stack_page();
    }

    pub(super) fn send_recording_chat_action(&self, action: tdlib::enums::ChatAction) {
        let Some(chat) = self.chat() else {
            return;
        };
        let topic_id = self.imp().topic_id.borrow().clone();
        utils::spawn(async move {
            let _ = chat.send_chat_action(topic_id, Some(action)).await;
        });
    }

    /// Shows or hides the real recording toolbar page for `--capture-showcase`
    /// without opening a PipeWire microphone stream.
    #[cfg(feature = "showcase")]
    pub(crate) fn set_showcase_recording_preview(
        &self,
        active: bool,
        elapsed_secs: i64,
        pulse_phase: f64,
        level: f64,
    ) {
        let imp = self.imp();
        if active {
            imp.recording_pulse_phase.set(pulse_phase);
            imp.recording_level.set(level.clamp(0.0, 1.0));
            imp.recording_timer_label
                .set_label(&media_playback::format_mm_ss(elapsed_secs));
            imp.cancel_recording_button.set_sensitive(true);
            imp.send_recording_button.set_sensitive(true);
            imp.action_bar_stack.set_visible_child_name("recording");
            imp.recording_dot.queue_draw();
        } else {
            self.update_stack_page();
        }
    }
}
