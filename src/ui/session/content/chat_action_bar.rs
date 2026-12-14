use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::anyhow;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use super::bot_commands;
use super::bot_hooks;
use super::reply_keyboard;
use crate::expressions;
use crate::i18n::gettext_f;
use crate::media_playback;
use crate::media_playback::MediaPlaybackService;
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::utils;
use crate::voice_recorder::VoiceRecorder;

const PHOTO_MIME_TYPES: &[&str] = &["image/png", "image/jpeg"];

/// Callback invoked with the current plain text of the message entry on every change.
#[derive(Clone)]
struct InlineQueryCallback(Rc<dyn Fn(&ChatActionBar, &str)>);

impl fmt::Debug for InlineQueryCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InlineQueryCallback")
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ChatActionBarState {
    #[default]
    Composing,
    Replying(i64),
    Editing(i64),
}

impl ChatActionBarState {
    fn replying(&self) -> i64 {
        match self {
            Self::Replying(message_id) => *message_id,
            _ => 0,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_action_bar.ui")]
    pub(crate) struct ChatActionBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) chat_action_in_cooldown: Cell<bool>,
        pub(super) state: Cell<ChatActionBarState>,
        pub(super) emoji_chooser: RefCell<Option<ui::EmojiStickerPicker>>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) basic_group_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) supergroup_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) voice_recorder: RefCell<Option<VoiceRecorder>>,
        pub(super) recording_timer_source: RefCell<Option<glib::SourceId>>,
        pub(super) recording_pulse_phase: Cell<f64>,
        pub(super) recording_level: Cell<f64>,
        pub(super) recording_busy: Cell<bool>,
        pub(super) recording_ticks: Cell<u32>,
        /// Commands of the bot of the current private chat
        pub(super) bot_commands: RefCell<Vec<tdlib::types::BotCommand>>,
        pub(super) bot_menu_button: RefCell<Option<tdlib::types::BotMenuButton>>,
        pub(super) bot_info_generation: Cell<u64>,
        /// Popover of the "Commands" button
        pub(super) menu_popover: OnceCell<gtk::Popover>,
        pub(super) menu_list: bot_commands::CommandList,
        /// Popover (and its list) showing the commands matching the typed `/` prefix
        pub(super) autocomplete: RefCell<Option<(gtk::Popover, bot_commands::CommandList)>>,
        /// Explicit `/start` parameter (deep link) for the current chat
        pub(super) start_parameter: RefCell<Option<String>>,
        /// The chat for which the bot has already been started from this bar
        pub(super) bot_started_chat: Cell<i64>,
        pub(super) reply_keyboard: reply_keyboard::ReplyKeyboardPanel,
        pub(super) keyboard_message: glib::WeakRef<model::Message>,
        pub(super) keyboard_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) keyboard_dismissed_for: Cell<i64>,
        pub(super) force_reply_for: Cell<i64>,
        pub(super) markup_generation: Cell<u64>,
        pub(super) inline_query_callback: RefCell<Option<InlineQueryCallback>>,
        #[template_child]
        pub(super) top_bar_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) top_bar_image: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) top_bar_title_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) top_bar_message_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) message_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) send_message_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) record_voice_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) cancel_recording_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) send_recording_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) recording_dot: TemplateChild<gtk::DrawingArea>,
        #[template_child]
        pub(super) recording_timer_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) select_file_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) restriction_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) action_bar_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) bot_commands_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub(super) bot_web_app_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) keyboard_toggle_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) start_bot_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatActionBar {
        const NAME: &'static str = "PaplChatActionBar";
        type Type = super::ChatActionBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action(
                "chat-action-bar.cancel-action",
                None,
                move |widget, _, _| {
                    widget.cancel_action();
                },
            );
            klass.install_action_async(
                "chat-action-bar.select-file",
                None,
                |widget, _, _| async move {
                    widget.select_file().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-message",
                None,
                |widget, _, _| async move {
                    if let ChatActionBarState::Editing(_) = widget.imp().state.get() {
                        widget.edit_message().await;
                    } else {
                        widget.send_text_message().await;
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.join-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    match tdlib::functions::join_chat(chat.id(), chat.session_().client_().id())
                        .await
                    {
                        Ok(_) => {
                            let sidebar = utils::ancestor::<_, ui::Sidebar>(&widget);
                            // Select chat recently joined by the user
                            sidebar.set_selected_chat(Some(&chat));
                        }
                        Err(e) => {
                            log::warn!("Failed to join chat: {e:?}");
                            utils::show_toast(
                                &widget,
                                gettext_f("Failed to join chat: {error}", &[("error", &e.message)]),
                            );
                        }
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.toggle-mute",
                None,
                |widget, _, _| async move {
                    widget.toggle_mute().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.start-voice-recording",
                None,
                |widget, _, _| async move {
                    widget.start_voice_recording().await;
                },
            );
            klass.install_action(
                "chat-action-bar.cancel-voice-recording",
                None,
                move |widget, _, _| {
                    widget.cancel_voice_recording();
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-voice-recording",
                None,
                |widget, _, _| async move {
                    widget.send_voice_recording().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.start-bot",
                None,
                |widget, _, _| async move {
                    widget.start_bot().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.unblock-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    if let model::ChatType::Private(user) = chat.chat_type() {
                        let message_sender =
                            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                                user_id: user.id(),
                            });
                        let result = tdlib::functions::set_message_sender_block_list(
                            message_sender,
                            None,
                            chat.session_().client_().id(),
                        )
                        .await;
                        if let Err(e) = result {
                            log::warn!("Failed to unblock user: {:?}", e);
                        }
                    }
                },
            )
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatActionBar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.obj().set_chat(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.layout_manager()
                .and_then(|l| l.downcast::<gtk::BoxLayout>().ok())
                .unwrap()
                .set_orientation(gtk::Orientation::Vertical);

            self.message_entry.connect_formatted_text_notify(
                clone!(#[weak] obj, move |message_entry, _| {
                    // Enable the send-message action only when the message entry contains
                    // at least one non-whitespace character
                    let should_enable = message_entry
                        .formatted_text()
                        .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
                        .unwrap_or_default();
                    obj.action_set_enabled("chat-action-bar.send-message", should_enable);
                    obj.update_send_or_record_buttons();
                    obj.update_command_autocomplete();
                    obj.notify_inline_query_callback();

                    // Send typing action
                    utils::spawn(clone!(#[weak] obj, async move {
                        obj.send_chat_action(tdlib::enums::ChatAction::Typing).await;
                    }));
                }),
            );

            self.recording_dot.set_draw_func(clone!(
                #[weak]
                obj,
                move |_, cr, width, height| {
                    let phase = obj.imp().recording_pulse_phase.get();
                    let level = obj.imp().recording_level.get().clamp(0.0, 1.0);
                    let pulse = 0.5 + 0.5 * phase.sin();
                    let cx = width as f64 * 0.5;
                    let cy = height as f64 * 0.5;
                    let max_r = (width.min(height) as f64 * 0.5).max(1.0);
                    let r = (max_r * (0.62 + 0.25 * pulse + 0.13 * level)).min(max_r);
                    let alpha = 0.55 + 0.45 * pulse;
                    cr.set_source_rgba(0.88, 0.11, 0.14, alpha);
                    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            ));

            self.message_entry
                .connect_paste_clipboard(clone!(#[weak] obj, move |_| {
                    obj.handle_paste_action();
                }));

            self.message_entry
                .connect_emoji_button_press(clone!(#[weak] obj, move |_, button| {
                    obj.show_emoji_chooser(&button);
                }));

            // The message entry is always empty at this point, so disable the
            // send-message action
            obj.action_set_enabled("chat-action-bar.send-message", false);

            self.message_entry
                .connect_activate(clone!(#[weak] obj, move |_| {
                    obj.activate_action("chat-action-bar.send-message", None).unwrap()
                }));

            obj.create_signal_groups();
            obj.update_send_or_record_buttons();
            obj.setup_bot_widgets();
        }

        fn dispose(&self) {
            self.obj().stop_recording_timer();
            if let Some(recorder) = self.voice_recorder.take() {
                recorder.cancel();
            }
            if let (Some(msg), Some(hid)) =
                (self.keyboard_message.upgrade(), self.keyboard_handler.take())
            {
                msg.disconnect(hid);
            }
            if let Some((popover, _)) = self.autocomplete.take() {
                popover.unparent();
            }
            self.reply_keyboard.widget().unparent();
            self.top_bar_revealer.unparent();
            self.action_bar_stack.unparent();
            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.pause_animations();
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for ChatActionBar {}
}

glib::wrapper! {
    pub(crate) struct ChatActionBar(ObjectSubclass<imp::ChatActionBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatActionBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatActionBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("notification-settings"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        chat_signal_group.connect_notify_local(
            Some("block-list"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        chat_signal_group.connect_notify_local(
            Some("permissions"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        chat_signal_group.connect_notify_local(
            Some("last-message"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        chat_signal_group.connect_notify_local(
            Some("reply-markup-message-id"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_reply_markup();
            }),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let basic_group_signal_group = glib::SignalGroup::new::<model::BasicGroup>();
        basic_group_signal_group.connect_notify_local(
            Some("status"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        imp.basic_group_signal_group
            .set(basic_group_signal_group)
            .unwrap();

        let supergroup_signal_group = glib::SignalGroup::new::<model::Supergroup>();
        supergroup_signal_group.connect_notify_local(
            Some("status"),
            clone!(#[weak(rename_to = obj)] self, move |_, _| {
                obj.update_stack_page();
            }),
        );
        imp.supergroup_signal_group
            .set(supergroup_signal_group)
            .unwrap();
    }

    fn cancel_action(&self) {
        use ChatActionBarState::*;

        if let Editing(_) = self.imp().state.get() {
            // If we were editing, go back to the previous state by loading the
            // draft message if we have one, otherwise just reset everything
            // and go back to the "Composing" state.
            if let Some(draft_message) = self.chat().and_then(|c| c.draft_message()) {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            // We were probably replying, so just go back to "Composing" state
            self.set_state(Composing);
        }
    }

    fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        let old_state = imp.state.get();
        if old_state == state {
            return;
        }

        // If we were editing, reset the message entry
        if let ChatActionBarState::Editing(_) = old_state {
            self.imp().message_entry.set_formatted_text(None);
        }

        // If the new state is "Editing", save the current
        // message composition state as draft message first (non-blocking)
        if let ChatActionBarState::Editing(_) = state {
            if let Some(chat) = self.chat() {
                self.spawn_save_draft_for_chat(&chat, old_state);
            }
        }

        imp.state.set(state);

        self.update_top_bar();
        self.update_send_button();

        if let ChatActionBarState::Editing(message_id) = state {
            self.load_message_to_edit(message_id);
        }
    }

    fn update_top_bar(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Composing => {
                imp.top_bar_title_label.set_text(None);
                imp.top_bar_message_label.set_text(None);
                imp.top_bar_revealer.set_reveal_child(false);
            }
            Replying(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    // TODO: Make these labels auto update
                    imp.top_bar_title_label
                        .set_text(Some(&strings::message_sender(&message.sender(), true)));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            Editing(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&gettext("Edit Message")));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image.set_icon_name(Some("edit-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
        }
    }

    fn update_send_button(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Editing(_) => {
                imp.send_message_button.set_icon_name("done-symbolic");
            }
            _ => {
                imp.send_message_button.set_icon_name("go-up-symbolic");
            }
        }
        self.update_send_or_record_buttons();
    }

    fn update_send_or_record_buttons(&self) {
        let imp = self.imp();
        let has_text = imp
            .message_entry
            .formatted_text()
            .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
            .unwrap_or_default();
        let is_editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));
        let can_voice = self
            .chat()
            .map(|c| can_send_voice_notes(&c))
            .unwrap_or(false);

        let show_mic = !has_text && !is_editing && can_voice;
        imp.record_voice_button.set_visible(show_mic);
        imp.send_message_button.set_visible(!show_mic);
    }

    fn stop_recording_timer(&self) {
        if let Some(source_id) = self.imp().recording_timer_source.take() {
            source_id.remove();
        }
    }

    async fn start_voice_recording(&self) {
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
                recorder.cancel();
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

    fn cancel_voice_recording(&self) {
        let imp = self.imp();
        self.stop_recording_timer();
        let had_recorder = imp.voice_recorder.take().map(|r| r.cancel()).is_some();
        imp.recording_busy.set(false);
        if had_recorder {
            self.send_recording_chat_action(tdlib::enums::ChatAction::Cancel);
        }
        self.update_stack_page();
    }

    async fn send_voice_recording(&self) {
        let imp = self.imp();
        if imp.recording_busy.get() {
            return;
        }
        let Some(recorder) = imp.voice_recorder.take() else {
            self.update_stack_page();
            return;
        };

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
                if let Some(chat) = self.chat() {
                    let client_id = chat.session_().client_().id();
                    let chat_id = chat.id();
                    let topic_id = imp.topic_id.borrow().clone();
                    let reply_to = self.current_reply_to();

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

                    if let Err(e) = tdlib::functions::send_message(
                        chat_id, topic_id, reply_to, None, content, client_id,
                    )
                    .await
                    {
                        log::warn!("Error sending voice note: {e:?}");
                        utils::show_toast(self, gettext("Failed to send voice message"));
                    } else if matches!(imp.state.get(), ChatActionBarState::Replying(_)) {
                        self.set_state(ChatActionBarState::Composing);
                    }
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

    fn send_recording_chat_action(&self, action: tdlib::enums::ChatAction) {
        let Some(chat) = self.chat() else {
            return;
        };
        let chat_id = chat.id();
        let topic_id = self.imp().topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();
        utils::spawn(async move {
            let _ = tdlib::functions::send_chat_action(chat_id, topic_id, Some(action), client_id)
                .await;
        });
    }

    fn load_message_to_edit(&self, id: MessageId) {
        if let Some(chat) = self.chat() {
            let chat_id = chat.id();
            let client_id = chat.session_().client_().id();

            if let Some(message) = chat.message(id) {
                let text = match message.content().0 {
                    tdlib::enums::MessageContent::MessageText(data) => Some(data.text),
                    tdlib::enums::MessageContent::MessagePhoto(data) => Some(data.caption),
                    tdlib::enums::MessageContent::MessageVideo(data) => Some(data.caption),
                    tdlib::enums::MessageContent::MessageDocument(data) => Some(data.caption),
                    tdlib::enums::MessageContent::MessageAnimation(data) => Some(data.caption),
                    tdlib::enums::MessageContent::MessageAudio(data) => Some(data.caption),
                    other => {
                        log::warn!("Editing is not yet supported for message content: {other:?}");
                        None
                    }
                };

                if let Some(text) = text {
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            match tdlib::functions::get_markdown_text(text, client_id).await {
                                Ok(tdlib::enums::FormattedText::FormattedText(markdown_text)) => {
                                    if obj.imp().state.get() == ChatActionBarState::Editing(id)
                                        && obj.chat().map(|c| c.id()) == Some(chat_id)
                                    {
                                        obj.imp().message_entry.set_formatted_text(Some(
                                            model::BoxedFormattedText(markdown_text),
                                        ));
                                    }
                                }
                                Err(e) => {
                                    log::warn!("Failed to get markdown text for edit: {e:?}");
                                }
                            }
                        }
                    ));
                } else {
                    self.cancel_action();
                }
            }
        }
    }

    fn reset(&self) {
        self.set_state(ChatActionBarState::Composing);
        self.imp().message_entry.set_formatted_text(None);
    }

    async fn compose_text_message(&self) -> Option<tdlib::enums::InputMessageContent> {
        if let Some(formatted_text) = self.imp().message_entry.as_markdown().await {
            let content = tdlib::types::InputMessageText {
                text: formatted_text,
                link_preview_options: None,
                clear_draft: true,
            };

            Some(tdlib::enums::InputMessageContent::InputMessageText(content))
        } else {
            None
        }
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        self.imp().topic_id.replace(topic_id);
    }

    fn show_emoji_chooser(&self, parent: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let chooser = {
            let mut slot = imp.emoji_chooser.borrow_mut();
            if let Some(existing) = slot.clone() {
                existing
            } else {
                let picker = match self.chat() {
                    Some(chat) => ui::EmojiStickerPicker::new(&chat.session_()),
                    None => ui::EmojiStickerPicker::new_empty(),
                };
                picker.set_parent(parent);
                picker.connect_emoji_picked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |emoji| {
                        obj.imp().message_entry.insert_at_cursor(emoji);
                    }
                ));
                picker.connect_custom_emoji_picked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_id, emoji| {
                        obj.imp().message_entry.insert_at_cursor(emoji);
                    }
                ));
                picker.connect_sticker_picked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |sticker| {
                        utils::spawn(clone!(
                            #[weak]
                            obj,
                            async move {
                                obj.send_sticker(sticker).await;
                            }
                        ));
                    }
                ));
                picker.connect_animation_picked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |animation| {
                        utils::spawn(clone!(
                            #[weak]
                            obj,
                            async move {
                                obj.send_animation(animation).await;
                            }
                        ));
                    }
                ));
                picker.connect_hide(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |picker| {
                        picker.pause_animations();
                        obj.imp().message_entry.grab_focus();
                    }
                ));
                *slot = Some(picker.clone());
                picker
            }
        };

        if let Some(chat) = self.chat() {
            chooser.set_session(Some(&chat.session_()));
        }
        chooser.popup();
    }

    async fn send_sticker(&self, sticker: tdlib::types::Sticker) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = self.current_reply_to();

        let input_file = if !sticker.sticker.remote.id.is_empty() {
            tdlib::enums::InputFile::Remote(tdlib::types::InputFileRemote {
                id: sticker.sticker.remote.id,
            })
        } else {
            tdlib::enums::InputFile::Id(tdlib::types::InputFileId {
                id: sticker.sticker.id,
            })
        };

        let content =
            tdlib::enums::InputMessageContent::InputMessageSticker(tdlib::types::InputMessageSticker {
                sticker: input_file,
                thumbnail: None,
                width: sticker.width,
                height: sticker.height,
                emoji: sticker.emoji,
            });

        if let Err(e) =
            tdlib::functions::send_message(chat_id, topic_id, reply_to, None, content, client_id)
                .await
        {
            log::warn!("Error sending sticker: {:?}", e);
        } else if matches!(self.imp().state.get(), ChatActionBarState::Replying(_)) {
            self.set_state(ChatActionBarState::Composing);
        }
    }

    async fn send_animation(&self, animation: tdlib::types::Animation) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = self.current_reply_to();

        let input_file = if !animation.animation.remote.id.is_empty() {
            tdlib::enums::InputFile::Remote(tdlib::types::InputFileRemote {
                id: animation.animation.remote.id,
            })
        } else {
            tdlib::enums::InputFile::Id(tdlib::types::InputFileId {
                id: animation.animation.id,
            })
        };

        let content = tdlib::enums::InputMessageContent::InputMessageAnimation(
            tdlib::types::InputMessageAnimation {
                animation: input_file,
                thumbnail: None,
                added_sticker_file_ids: Vec::new(),
                duration: animation.duration,
                width: animation.width,
                height: animation.height,
                caption: None,
                show_caption_above_media: false,
                has_spoiler: false,
            },
        );

        if let Err(e) =
            tdlib::functions::send_message(chat_id, topic_id, reply_to, None, content, client_id)
                .await
        {
            log::warn!("Error sending animation: {:?}", e);
        } else if matches!(self.imp().state.get(), ChatActionBarState::Replying(_)) {
            self.set_state(ChatActionBarState::Composing);
        }
    }

    fn current_reply_to(&self) -> Option<tdlib::enums::InputMessageReplyTo> {
        match self.imp().state.get() {
            ChatActionBarState::Replying(message_id) if message_id != 0 => {
                Some(tdlib::enums::InputMessageReplyTo::Message(
                    tdlib::types::InputMessageReplyToMessage {
                        message_id,
                        quote: None,
                        checklist_task_id: 0,
                    },
                ))
            }
            _ => None,
        }
    }

    async fn select_file(&self) {
        let dialog = gtk::FileDialog::new();
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };

        let all_filter = gtk::FileFilter::new();
        all_filter.set_name(Some(&gettext("All Files")));
        all_filter.add_pattern("*");
        filters.append(&all_filter);

        let media_filter = gtk::FileFilter::new();
        media_filter.set_name(Some(&gettext("Media (Images, Videos, Audio)")));
        for mime in PHOTO_MIME_TYPES {
            media_filter.add_mime_type(mime);
        }
        media_filter.add_mime_type("image/webp");
        media_filter.add_mime_type("image/gif");
        media_filter.add_mime_type("video/*");
        media_filter.add_mime_type("audio/*");
        filters.append(&media_filter);

        let image_filter = gtk::FileFilter::new();
        image_filter.set_name(Some(&gettext("Images")));
        for mime in PHOTO_MIME_TYPES {
            image_filter.add_mime_type(mime);
        }
        image_filter.add_mime_type("image/webp");
        filters.append(&image_filter);

        dialog.set_filters(Some(&filters));
        dialog.set_default_filter(Some(&all_filter));

        if let Ok(file) = dialog.open_future(Some(&parent)).await {
            let Some(path) = file.path().and_then(|p| p.to_str().map(str::to_string)) else {
                return;
            };
            let Some(chat) = self.chat() else {
                return;
            };

            let window = ui::SendMediaWindow::new(
                &parent,
                &chat,
                path,
                self.imp().state.get().replying(),
            );
            window.set_topic_id(self.imp().topic_id.borrow().clone());
            window.present();
        }
    }

    async fn edit_message(&self) {
        if let Some(chat) = self.chat() {
            if let ChatActionBarState::Editing(message_id) = self.imp().state.get() {
                if let Some(message) = self.compose_text_message().await {
                    let client_id = chat.session_().client_().id();
                    let chat_id = chat.id();

                    let result = tdlib::functions::edit_message_text(
                        chat_id, message_id, message, client_id,
                    )
                    .await;
                    if let Err(e) = result {
                        log::warn!("Error editing a text message: {:?}", e);
                    }

                    self.cancel_action();
                }
            }
        }
    }

    async fn send_text_message(&self) {
        if let Some(chat) = self.chat() {
            if let Some(message) = self.compose_text_message().await {
                let client_id = chat.session_().client_().id();
                let chat_id = chat.id();
                let topic_id = self.imp().topic_id.borrow().clone();
                let reply_to = self.current_reply_to();

                // Send the message
                let result = tdlib::functions::send_message(
                    chat_id, topic_id, reply_to, None, message, client_id,
                )
                .await;
                if let Err(e) = result {
                    log::warn!("Error sending a message: {:?}", e);
                }

                self.reset();
            }
        }
    }

    fn is_chat_muted(&self) -> bool {
        let chat = self.chat().unwrap();
        let notifications = chat.notification_settings().0;
        if notifications.use_default_mute_for {
            chat.session_()
                .channel_chats_notification_settings()
                .0
                .mute_for
                != 0
        } else {
            notifications.mute_for != 0
        }
    }

    async fn toggle_mute(&self) {
        let chat = self.chat().unwrap();
        let mut notifications = chat.clone().notification_settings().0;
        let default = chat.session_().channel_chats_notification_settings().0;
        if default.mute_for == notifications.mute_for {
            notifications.use_default_mute_for = false;
            if notifications.mute_for == 0 {
                let now = glib::DateTime::now_utc().unwrap().to_unix() as i32;
                notifications.mute_for = i32::MAX - now
            } else {
                notifications.mute_for = 0
            }
        } else {
            notifications.use_default_mute_for = true;
        }

        let result = tdlib::functions::set_chat_notification_settings(
            chat.id(),
            notifications.clone(),
            chat.session_().client_().id(),
        )
        .await;
        if let Err(e) = result {
            log::warn!("Failed to unmute/mute chat: {:?}", e);
        }
    }

    fn spawn_save_draft_for_chat(&self, chat: &model::Chat, state: ChatActionBarState) {
        if !can_send_messages(chat) || matches!(state, ChatActionBarState::Editing(_)) {
            return;
        }

        let current_text = self.imp().message_entry.formatted_text().map(|f| f.0);
        let reply_message_id = match state {
            ChatActionBarState::Replying(message_id) if message_id != 0 => Some(message_id),
            _ => None,
        };

        let existing_draft = chat.draft_message();
        let existing_text = existing_draft.as_ref().and_then(|d| match &d.0.input_message_text {
            tdlib::enums::InputMessageContent::InputMessageText(content) => {
                Some(content.text.text.as_str())
            }
            _ => None,
        });
        let existing_reply_id = existing_draft.as_ref().and_then(|d| match &d.0.reply_to {
            Some(tdlib::enums::InputMessageReplyTo::Message(r)) if r.message_id != 0 => {
                Some(r.message_id)
            }
            _ => None,
        });

        let new_text_str = current_text
            .as_ref()
            .map(|t| t.text.as_str())
            .filter(|t| !t.is_empty());

        // Skip IPC if draft hasn't changed (including empty → empty)
        if existing_text == new_text_str && existing_reply_id == reply_message_id {
            return;
        }

        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let reply_to = reply_message_id.map(|message_id| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
            })
        });

        utils::spawn(async move {
            let draft_message = if let Some(text) = current_text.filter(|t| !t.text.is_empty()) {
                let parsed = tdlib::functions::parse_markdown(text.clone(), client_id)
                    .await
                    .map(|tdlib::enums::FormattedText::FormattedText(t)| t)
                    .unwrap_or(text);

                let date = glib::DateTime::now_local()
                    .map(|dt| dt.to_unix() as i32)
                    .unwrap_or(0);

                Some(tdlib::types::DraftMessage {
                    reply_to,
                    date,
                    input_message_text: tdlib::enums::InputMessageContent::InputMessageText(
                        tdlib::types::InputMessageText {
                            text: parsed,
                            link_preview_options: None,
                            clear_draft: true,
                        },
                    ),
                    effect_id: 0,
                    suggested_post_info: None,
                })
            } else {
                None
            };

            if let Err(e) =
                tdlib::functions::set_chat_draft_message(chat_id, None, draft_message, client_id)
                    .await
            {
                log::warn!("Error setting a draft message: {e:?}");
            }
        });
    }

    fn load_draft_message(&self, message: model::BoxedDraftMessage) {
        let imp = self.imp();

        if let Some(tdlib::enums::InputMessageReplyTo::Message(reply_to)) = &message.0.reply_to {
            self.set_state(ChatActionBarState::Replying(reply_to.message_id));
        } else {
            self.set_state(ChatActionBarState::Composing);
        }

        if let tdlib::enums::InputMessageContent::InputMessageText(content) =
            message.0.input_message_text
        {
            imp.message_entry
                .set_formatted_text(Some(model::BoxedFormattedText(content.text)));
        } else {
            log::warn!(
                "Unexpected draft message type: {:?}",
                message.0.input_message_text
            );
            imp.message_entry.set_formatted_text(None);
        }
    }

    async fn send_chat_action(&self, action: tdlib::enums::ChatAction) {
        let imp = self.imp();
        if imp.chat_action_in_cooldown.get() {
            return;
        }

        if let Some(chat) = self.chat() {
            let client_id = chat.session_().client_().id();
            let chat_id = chat.id();

            // Enable chat action cooldown right away
            imp.chat_action_in_cooldown.set(true);

            // Send typing action
            let result =
                tdlib::functions::send_chat_action(chat_id, None, Some(action), client_id).await;
            if result.is_ok() {
                glib::timeout_add_seconds_local_once(
                    5,
                    clone!(#[weak(rename_to = obj)] self, move || {
                        obj.imp().chat_action_in_cooldown.set(false);
                    }),
                );
            } else {
                imp.chat_action_in_cooldown.set(false);
            }
        }
    }

    pub(crate) fn handle_paste_action(&self) {
        if let Some(chat) = self.chat() {
            utils::spawn(clone!(#[weak(rename_to = obj)] self, async move {
                if let Err(e) = obj.handle_image_clipboard(chat).await {
                    log::warn!("Error on pasting an image: {:?}", e);
                }
            }));
        }
    }

    async fn handle_image_clipboard(&self, chat: model::Chat) -> Result<(), anyhow::Error> {
        if let Ok((stream, mime)) = self
            .clipboard()
            .read_future(PHOTO_MIME_TYPES, glib::Priority::DEFAULT)
            .await
        {
            let extension = match mime.as_str() {
                "image/png" => "png",
                "image/jpeg" | "image/jpg" => "jpg",
                other => {
                    log::warn!("Unsupported pasted image MIME type: {other}");
                    return Ok(());
                }
            };

            let temp_dir = utils::temp_dir()
                .ok_or_else(|| anyhow!("The temporary directory doesn't exist"))?;
            let path = temp_dir.join("clipboard").with_extension(extension);

            save_stream_to_file(stream, &path).await?;

            let parent = self.root().and_downcast().unwrap();
            let path = path.to_str().unwrap().to_string();
            let window = ui::SendMediaWindow::new(
                &parent,
                &chat,
                path,
                self.imp().state.get().replying(),
            );
            window.set_topic_id(self.imp().topic_id.borrow().clone());
            window.present();
        }

        Ok(())
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if old_chat.as_ref() == chat {
            return;
        }

        if let Some(old_chat) = old_chat {
            self.cancel_voice_recording();
            self.spawn_save_draft_for_chat(&old_chat, self.imp().state.get());
        }

        let imp = self.imp();
        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        if let Some(chat) = chat {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }

            imp.chat_action_in_cooldown.set(false);

            // Handle restriction_label caption
            let restriction_label_binding = expressions::restriction_expression(chat).bind(
                &*imp.restriction_label,
                "label",
                Some(chat),
            );

            bindings.push(restriction_label_binding);
        }

        imp.chat.set(chat);
        imp.topic_id.replace(None);
        if let Some(picker) = imp.emoji_chooser.borrow().clone() {
            picker.set_session(chat.map(|c| c.session_()).as_ref());
        }

        drop(bindings);
        self.reset_bot_state();

        self.update_stack_page();
        self.update_signal_groups();

        self.update_reply_markup();
        self.fetch_bot_info();

        self.notify("chat");
    }

    pub(crate) fn reply_to_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Replying(id));
    }

    pub(crate) fn edit_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Editing(id));
    }

    fn update_stack_page(&self) {
        if let Some(chat) = self.chat() {
            let imp = self.imp();

            if (imp.voice_recorder.borrow().is_some() || imp.recording_busy.get())
                && can_send_voice_notes(&chat)
            {
                imp.action_bar_stack.set_visible_child_name("recording");
                return;
            }

            match chat.chat_type() {
                model::ChatType::Private(user) => {
                    let is_deleted = matches!(user.user_type().0, tdlib::enums::UserType::Deleted);
                    let is_blocked = chat.is_blocked();
                    if is_deleted {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else if self.needs_bot_start(&chat, &user) {
                        imp.action_bar_stack.set_visible_child_name("start");
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Secret(secret) => {
                    let is_closed = matches!(secret.state(), model::SecretChatState::Closed);
                    let is_blocked = chat.is_blocked();
                    if is_closed {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Supergroup(data) if data.is_channel() => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Creator(_)
                    | tdlib::enums::ChatMemberStatus::Administrator(_) => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("mute");

                        if self.is_chat_muted() {
                            imp.mute_button.set_label(&gettext("Unmute"));
                        } else {
                            imp.mute_button.set_label(&gettext("Mute"));
                        }
                    }
                },
                model::ChatType::Supergroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(data)
                        if !data.permissions.can_send_basic_messages =>
                    {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
                model::ChatType::BasicGroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(_) => {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
            }
            self.update_send_or_record_buttons();
        }
    }

    fn update_signal_groups(&self) {
        let imp = self.imp();

        let chat = self.chat();
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(chat.as_ref());

        let basic_group = chat
            .as_ref()
            .and_then(|c| c.chat_type().basic_group().cloned());
        imp.basic_group_signal_group
            .get()
            .unwrap()
            .set_target(basic_group.as_ref());

        let supergroup = chat.and_then(|c| c.chat_type().supergroup().cloned());
        imp.supergroup_signal_group
            .get()
            .unwrap()
            .set_target(supergroup.as_ref());
    }
}

/// Bots: `/start`, command menu and autocomplete, reply keyboards.
impl ChatActionBar {
    /// The message entry, e.g. to observe or edit the text being composed.
    pub(crate) fn message_entry(&self) -> ui::MessageEntry {
        self.imp().message_entry.get()
    }

    /// Replaces the content of the message entry with `text`, focuses it and moves
    /// the cursor to the end. Used e.g. for "switch inline" buttons (`@bot query`).
    pub(crate) fn prefill_text(&self, text: &str) {
        let entry = self.message_entry();
        entry.set_formatted_text(Some(model::BoxedFormattedText(tdlib::types::FormattedText {
            text: text.to_owned(),
            entities: vec![],
        })));
        entry.grab_focus();
    }

    /// Clears the message entry and resets any active reply/edit state back to Composing.
    #[allow(dead_code)]
    pub(crate) fn clear_entry_and_reply(&self) {
        self.reset();
    }

    /// Registers a callback that receives the plain text of the message entry on every
    /// change (e.g. to detect `@bot query` inline queries).
    pub(crate) fn set_inline_query_callback(
        &self,
        callback: Option<Box<dyn Fn(&ChatActionBar, &str)>>,
    ) {
        self.imp()
            .inline_query_callback
            .replace(callback.map(|cb| InlineQueryCallback(Rc::from(cb))));
    }

    /// Shows the prominent "Start" button for the current bot chat. The optional
    /// `parameter` (deep link payload) is passed to `send_bot_start_message`.
    pub(crate) fn show_bot_start(&self, parameter: Option<String>) {
        self.imp()
            .start_parameter
            .replace(Some(parameter.unwrap_or_default()));
        self.update_stack_page();
    }

    /// Sends `text` as a plain text message (no markdown parsing).
    pub(crate) async fn send_plain_text(&self, text: String) -> Result<(), tdlib::types::Error> {
        self.send_content(tdlib::enums::InputMessageContent::InputMessageText(
            tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: vec![],
                },
                link_preview_options: None,
                clear_draft: false,
            },
        ))
        .await
    }

    /// Sends arbitrary message content to the current chat/topic, honoring the reply state.
    pub(crate) async fn send_content(
        &self,
        content: tdlib::enums::InputMessageContent,
    ) -> Result<(), tdlib::types::Error> {
        let chat = self.chat().ok_or_else(|| tdlib::types::Error {
            code: -1,
            message: "No chat is opened".into(),
        })?;
        let client_id = chat.session_().client_().id();
        let topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = self.current_reply_to();

        tdlib::functions::send_message(chat.id(), topic_id, reply_to, None, content, client_id)
            .await?;

        if matches!(self.imp().state.get(), ChatActionBarState::Replying(_)) {
            self.set_state(ChatActionBarState::Composing);
        }
        Ok(())
    }

    fn setup_bot_widgets(&self) {
        let imp = self.imp();

        // Reply keyboard panel below the entry
        imp.reply_keyboard.widget().set_parent(self);
        imp.reply_keyboard.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.on_keyboard_button(button)
        ));
        imp.keyboard_toggle_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.imp().reply_keyboard.set_revealed(button.is_active())
        ));

        // "Commands" menu
        let popover = gtk::Popover::new();
        popover.set_child(Some(imp.menu_list.widget()));
        imp.bot_commands_button.set_popover(Some(&popover));
        imp.menu_list.set_on_pick(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            popover,
            move |command| {
                popover.popdown();
                obj.send_command(command);
            }
        ));
        let _ = imp.menu_popover.set(popover);

        // Mini App menu button
        imp.bot_web_app_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.open_menu_web_app()
        ));

        // Keyboard navigation for the `/` autocomplete (runs before the text view)
        let key_controller = gtk::EventControllerKey::new();
        key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifier| obj.handle_autocomplete_key(key, modifier)
        ));
        imp.message_entry.add_controller(key_controller);
    }

    /// Clears everything that depends on the previously opened chat.
    fn reset_bot_state(&self) {
        let imp = self.imp();

        imp.bot_commands.take();
        imp.bot_menu_button.take();
        imp.start_parameter.take();
        imp.keyboard_dismissed_for.set(0);
        imp.force_reply_for.set(0);

        self.hide_autocomplete();
        self.update_bot_ui();
        self.apply_reply_markup(None);
    }

    fn needs_bot_start(&self, chat: &model::Chat, user: &model::User) -> bool {
        let imp = self.imp();
        user.is_bot()
            && imp.bot_started_chat.get() != chat.id()
            && (imp.start_parameter.borrow().is_some() || chat.last_message().is_none())
    }

    async fn start_bot(&self) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };

        let parameter = imp.start_parameter.borrow().clone().unwrap_or_default();
        imp.start_bot_button.set_sensitive(false);

        let result = tdlib::functions::send_bot_start_message(
            user.id(),
            chat.id(),
            parameter,
            chat.session_().client_().id(),
        )
        .await;

        imp.start_bot_button.set_sensitive(true);

        match result {
            Ok(_) => {
                imp.start_parameter.take();
                imp.bot_started_chat.set(chat.id());
                if self.chat().as_ref() == Some(&chat) {
                    self.update_stack_page();
                    imp.message_entry.grab_focus();
                }
            }
            Err(e) => {
                log::warn!("Failed to start bot: {e:?}");
                utils::show_toast(
                    self,
                    gettext_f("Failed to start the bot: {error}", &[("error", &e.message)]),
                );
            }
        }
    }

    /// Loads the commands and the menu button of the bot of the current private chat.
    fn fetch_bot_info(&self) {
        let imp = self.imp();
        let generation = imp.bot_info_generation.get() + 1;
        imp.bot_info_generation.set(generation);

        let Some(chat) = self.chat() else {
            return;
        };
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };
        if !user.is_bot() {
            return;
        }

        let user_id = user.id();
        let client_id = chat.session_().client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_user_full_info(user_id, client_id).await;
                let imp = obj.imp();
                if imp.bot_info_generation.get() != generation {
                    return;
                }

                match result {
                    Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => {
                        let bot_info = info.bot_info;
                        imp.bot_commands.replace(
                            bot_info
                                .as_ref()
                                .map(|b| b.commands.clone())
                                .unwrap_or_default(),
                        );
                        imp.bot_menu_button
                            .replace(bot_info.and_then(|b| b.menu_button));
                        obj.update_bot_ui();
                    }
                    Err(e) => log::warn!("Failed to get bot info (user={user_id}): {e:?}"),
                }
            }
        ));
    }

    /// Shows or hides the "Commands" / Mini App menu buttons.
    fn update_bot_ui(&self) {
        let imp = self.imp();

        let menu_button = imp
            .bot_menu_button
            .borrow()
            .clone()
            .filter(|b| !b.url.is_empty());
        let has_commands = !imp.bot_commands.borrow().is_empty();

        match &menu_button {
            Some(menu_button) => {
                let label = if menu_button.text.is_empty() {
                    gettext("Open")
                } else {
                    menu_button.text.clone()
                };
                imp.bot_web_app_button.set_label(&label);
                imp.bot_web_app_button.set_visible(true);
            }
            None => imp.bot_web_app_button.set_visible(false),
        }

        // A Mini App menu button replaces the commands button.
        imp.bot_commands_button
            .set_visible(has_commands && menu_button.is_none());
        imp.menu_list.set_commands(imp.bot_commands.borrow().iter());

        self.update_command_autocomplete();
    }

    fn open_menu_web_app(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };
        let Some(menu_button) = self.imp().bot_menu_button.borrow().clone() else {
            return;
        };

        bot_hooks::open_web_app(
            self,
            bot_hooks::BotWebAppRequest {
                chat,
                bot_user_id: user.id(),
                url: menu_button.url,
                button_text: menu_button.text,
                source: bot_hooks::BotWebAppSource::MenuButton,
            },
        );
    }

    /// Sends `/command` right away.
    fn send_command(&self, command: &tdlib::types::BotCommand) {
        self.hide_autocomplete();
        let text = bot_commands::command_text(command);

        // Remove the partially typed command, if any
        if self
            .imp()
            .message_entry
            .formatted_text()
            .is_some_and(|f| bot_commands::command_query(&f.0.text).is_some())
        {
            self.imp().message_entry.set_formatted_text(None);
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = obj.send_plain_text(text).await {
                    log::warn!("Failed to send bot command: {e:?}");
                    utils::show_toast(&obj, gettext("Failed to send message"));
                }
            }
        ));
    }

    /// Fills the entry with `/command ` so that arguments can be typed.
    fn complete_command(&self, command: &tdlib::types::BotCommand) {
        self.hide_autocomplete();
        self.prefill_text(&format!("{} ", bot_commands::command_text(command)));
    }

    fn hide_autocomplete(&self) {
        if let Some((popover, _)) = self.imp().autocomplete.borrow().as_ref() {
            popover.popdown();
        }
    }

    fn ensure_autocomplete(&self) -> (gtk::Popover, bot_commands::CommandList) {
        let imp = self.imp();
        if let Some(existing) = imp.autocomplete.borrow().clone() {
            return existing;
        }

        let list = bot_commands::CommandList::new();
        let popover = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .position(gtk::PositionType::Top)
            .halign(gtk::Align::Start)
            .focusable(false)
            .child(list.widget())
            .build();
        popover.add_css_class("menu");
        popover.set_parent(&*imp.message_entry);

        list.set_on_pick(clone!(
            #[weak(rename_to = obj)]
            self,
            move |command| obj.send_command(command)
        ));

        imp.autocomplete
            .replace(Some((popover.clone(), list.clone())));
        (popover, list)
    }

    /// Shows the commands matching the `/…` text being typed.
    fn update_command_autocomplete(&self) {
        let imp = self.imp();

        let text = imp
            .message_entry
            .formatted_text()
            .map(|f| f.0.text)
            .unwrap_or_default();
        let is_editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));

        let matches: Vec<tdlib::types::BotCommand> = if is_editing {
            Vec::new()
        } else {
            let commands = imp.bot_commands.borrow();
            match bot_commands::command_query(&text) {
                Some(query) if !commands.is_empty() => {
                    bot_commands::filter_commands(&commands, query)
                        .into_iter()
                        .cloned()
                        .collect()
                }
                _ => Vec::new(),
            }
        };

        if matches.is_empty() {
            self.hide_autocomplete();
            return;
        }

        let (popover, list) = self.ensure_autocomplete();
        list.set_commands(&matches);
        if !popover.is_visible() {
            popover.popup();
        }
    }

    fn handle_autocomplete_key(
        &self,
        key: gdk::Key,
        modifier: gdk::ModifierType,
    ) -> glib::Propagation {
        let imp = self.imp();

        let autocomplete = imp.autocomplete.borrow().clone();
        let Some((popover, list)) = autocomplete.filter(|(p, _)| p.is_visible()) else {
            return glib::Propagation::Proceed;
        };
        let _ = popover;

        match key {
            gdk::Key::Down => {
                list.move_selection(1);
                glib::Propagation::Stop
            }
            gdk::Key::Up => {
                list.move_selection(-1);
                glib::Propagation::Stop
            }
            gdk::Key::Escape => {
                self.hide_autocomplete();
                glib::Propagation::Stop
            }
            gdk::Key::Tab => match list.selected_command() {
                Some(command) => {
                    self.complete_command(&command);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            },
            gdk::Key::Return | gdk::Key::KP_Enter => {
                let has_ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
                let has_other = modifier
                    .intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK);
                let would_send = if crate::application::send_with_ctrl_enter() {
                    has_ctrl && !has_other
                } else {
                    !has_ctrl && !has_other
                };
                if !would_send {
                    return glib::Propagation::Proceed;
                }

                // If the command is already fully typed, let the normal send path handle it.
                let text = imp
                    .message_entry
                    .formatted_text()
                    .map(|f| f.0.text)
                    .unwrap_or_default();
                let exact = bot_commands::command_query(&text).is_some_and(|query| {
                    bot_commands::is_exact_match(&imp.bot_commands.borrow(), query)
                });
                if exact {
                    return glib::Propagation::Proceed;
                }

                match list.selected_command() {
                    Some(command) => {
                        self.send_command(&command);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            }
            _ => glib::Propagation::Proceed,
        }
    }

    fn notify_inline_query_callback(&self) {
        let callback = self.imp().inline_query_callback.borrow().clone();
        if let Some(callback) = callback {
            let text = self
                .imp()
                .message_entry
                .formatted_text()
                .map(|f| f.0.text)
                .unwrap_or_default();
            (callback.0)(self, &text);
        }
    }

    /// Re-evaluates which message carries the active reply markup of the chat.
    fn update_reply_markup(&self) {
        let imp = self.imp();
        let generation = imp.markup_generation.get() + 1;
        imp.markup_generation.set(generation);

        let Some(chat) = self.chat() else {
            self.apply_reply_markup(None);
            return;
        };

        let message_id = chat.reply_markup_message_id();
        if message_id == 0 {
            self.apply_reply_markup(None);
            return;
        }

        if let Some(message) = chat.message(message_id) {
            self.apply_reply_markup(Some(&message));
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match chat.fetch_message(message_id).await {
                    Ok(message) => {
                        if obj.imp().markup_generation.get() == generation {
                            obj.apply_reply_markup(Some(&message));
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to fetch reply markup message {message_id}: {e:?}");
                    }
                }
            }
        ));
    }

    /// Shows the reply keyboard / force-reply state described by `message`'s reply markup.
    fn apply_reply_markup(&self, message: Option<&model::Message>) {
        use tdlib::enums::ReplyMarkup;

        let imp = self.imp();

        if let (Some(old), Some(handler)) =
            (imp.keyboard_message.upgrade(), imp.keyboard_handler.take())
        {
            old.disconnect(handler);
        }
        imp.keyboard_message.set(message);

        let previous_force_reply = imp.force_reply_for.replace(0);
        let mut placeholder: Option<String> = None;
        let mut keyboard_shown = false;

        if let Some(message) = message {
            let handler = message.connect_reply_markup_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.update_reply_markup()
            ));
            imp.keyboard_handler.replace(Some(handler));

            match message.reply_markup() {
                Some(ReplyMarkup::ShowKeyboard(keyboard)) => {
                    imp.reply_keyboard.populate(&keyboard);
                    imp.keyboard_toggle_button.set_visible(true);
                    imp.keyboard_toggle_button
                        .set_active(imp.keyboard_dismissed_for.get() != message.id());
                    placeholder = Some(keyboard.input_field_placeholder)
                        .filter(|placeholder| !placeholder.is_empty());
                    keyboard_shown = true;
                }
                Some(ReplyMarkup::ForceReply(force_reply)) => {
                    imp.force_reply_for.set(message.id());
                    if matches!(imp.state.get(), ChatActionBarState::Composing) {
                        self.set_state(ChatActionBarState::Replying(message.id()));
                    }
                    placeholder = Some(force_reply.input_field_placeholder)
                        .filter(|placeholder| !placeholder.is_empty());
                }
                _ => {}
            }
        }

        if !keyboard_shown {
            imp.keyboard_toggle_button.set_visible(false);
            imp.keyboard_toggle_button.set_active(false);
            imp.reply_keyboard.clear();
        }

        // Leave the force-reply state once it is no longer requested.
        if previous_force_reply != 0
            && previous_force_reply != imp.force_reply_for.get()
            && imp.state.get() == ChatActionBarState::Replying(previous_force_reply)
        {
            self.set_state(ChatActionBarState::Composing);
        }

        let placeholder = placeholder.unwrap_or_else(|| gettext("Message"));
        imp.message_entry
            .set_placeholder_text(Some(placeholder.as_str()));
    }

    fn on_keyboard_button(&self, button: &tdlib::types::KeyboardButton) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let message_id = chat.reply_markup_message_id();
        if message_id == 0 {
            return;
        }

        if imp.reply_keyboard.one_time() {
            imp.keyboard_dismissed_for.set(message_id);
            imp.keyboard_toggle_button.set_active(false);
        }

        let button = button.clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                reply_keyboard::handle_keyboard_button(&obj, message_id, button).await;
            }
        ));
    }
}

fn can_send_messages(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;

    match chat.chat_type() {
        model::ChatType::Private(user) => {
            !chat.is_blocked() && !matches!(user.user_type().0, tdlib::enums::UserType::Deleted)
        }
        model::ChatType::Secret(secret) => {
            !chat.is_blocked() && !matches!(secret.state(), model::SecretChatState::Closed)
        }
        model::ChatType::Supergroup(data) if data.is_channel() => {
            matches!(data.status().0, Creator(_) | Administrator(_))
        }
        model::ChatType::Supergroup(data) => match data.status().0 {
            Creator(_) | Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_basic_messages,
            Restricted(restricted) => {
                chat.permissions().0.can_send_basic_messages
                    && restricted.permissions.can_send_basic_messages
            }
            Left | Banned(_) => false,
        },
        model::ChatType::BasicGroup(data) => match data.status().0 {
            Creator(_) | Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_basic_messages,
            Restricted(restricted) => {
                chat.permissions().0.can_send_basic_messages
                    && restricted.permissions.can_send_basic_messages
            }
            Left | Banned(_) => false,
        },
    }
}

fn can_send_voice_notes(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;

    match chat.chat_type() {
        model::ChatType::Private(user) => {
            !chat.is_blocked() && !matches!(user.user_type().0, tdlib::enums::UserType::Deleted)
        }
        model::ChatType::Secret(secret) => {
            !chat.is_blocked() && !matches!(secret.state(), model::SecretChatState::Closed)
        }
        model::ChatType::Supergroup(data) if data.is_channel() => {
            matches!(data.status().0, Creator(_) | Administrator(_))
        }
        model::ChatType::Supergroup(data) => match data.status().0 {
            Creator(_) | Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_voice_notes,
            Restricted(restricted) => {
                chat.permissions().0.can_send_voice_notes
                    && restricted.permissions.can_send_voice_notes
            }
            Left | Banned(_) => false,
        },
        model::ChatType::BasicGroup(data) => match data.status().0 {
            Creator(_) | Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_voice_notes,
            Restricted(restricted) => {
                chat.permissions().0.can_send_voice_notes
                    && restricted.permissions.can_send_voice_notes
            }
            Left | Banned(_) => false,
        },
    }
}

async fn save_stream_to_file(
    stream: gio::InputStream,
    path: impl AsRef<std::path::Path>,
) -> Result<(), glib::Error> {
    let file = gio::File::for_path(path);
    let file_stream = file
        .replace_future(
            None,
            false,
            gio::FileCreateFlags::REPLACE_DESTINATION,
            glib::Priority::DEFAULT,
        )
        .await?;

    file_stream
        .splice_future(
            &stream,
            gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
            glib::Priority::DEFAULT,
        )
        .await?;

    Ok(())
}
