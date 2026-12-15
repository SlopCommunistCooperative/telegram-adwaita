use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::OnceLock;

use anyhow::anyhow;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;


mod bot;
mod recording;
use super::bot_commands;
use super::reply_keyboard;
use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::utils;
use crate::services::voice_recorder::VoiceRecorder;

const PHOTO_MIME_TYPES: &[&str] = &["image/png", "image/jpeg"];

/// Callback invoked with the current plain text of the message entry on every change.
pub(super) type InlineQueryCallbackFn = dyn Fn(&ChatActionBar, &str);

#[derive(Clone)]
struct InlineQueryCallback(pub(super) Rc<InlineQueryCallbackFn>);

impl fmt::Debug for InlineQueryCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InlineQueryCallback")
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatActionBarState {
    #[default]
    Composing,
    Replying(i64),
    Editing(i64),
}

impl ChatActionBarState {
    pub(super) fn replying(&self) -> i64 {
        match self {
            Self::Replying(message_id) => *message_id,
            _ => 0,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/chat_action_bar.ui")]
    pub(crate) struct ChatActionBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) chat_action_in_cooldown: Cell<bool>,
        pub(super) suppress_typing: Cell<bool>,
        pub(super) is_loading_draft: Cell<bool>,
        pub(super) draft_load_generation: Cell<u64>,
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
                    let Some(chat) = widget.chat() else {
                        return;
                    };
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
                    let Some(chat) = widget.chat() else {
                        return;
                    };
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

                    // Send typing action unless text was updated programmatically
                    if !obj.imp().suppress_typing.get() {
                        obj.imp().is_loading_draft.set(false);
                        obj.imp()
                            .draft_load_generation
                            .set(obj.imp().draft_load_generation.get().wrapping_add(1));
                        utils::spawn(clone!(#[weak] obj, async move {
                            obj.send_chat_action(tdlib::enums::ChatAction::Typing).await;
                        }));
                    }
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
                    let _ = obj.activate_action("chat-action-bar.send-message", None);
                }));

            obj.create_signal_groups();
            obj.update_send_or_record_buttons();
            obj.setup_bot_widgets();
        }

        fn dispose(&self) {
            self.obj().stop_recording_timer();
            if let Some(recorder) = self.voice_recorder.take() {
                gio::spawn_blocking(move || recorder.cancel());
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

    pub(super) fn set_entry_text_silently(&self, text: Option<model::BoxedFormattedText>) {
        let imp = self.imp();
        let prev = imp.suppress_typing.replace(true);
        imp.message_entry.set_formatted_text(text);
        imp.suppress_typing.set(prev);
    }

    fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        let old_state = imp.state.get();
        if old_state == state {
            return;
        }

        // If we were editing, reset the message entry
        if let ChatActionBarState::Editing(_) = old_state {
            self.set_entry_text_silently(None);
        }

        // If the new state is "Editing", save the current
        // message composition state as draft message first (non-blocking)
        if let ChatActionBarState::Editing(_) = state {
            imp.is_loading_draft.set(false);
            imp.draft_load_generation
                .set(imp.draft_load_generation.get().wrapping_add(1));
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
                    let target_topic_id = self.imp().topic_id.borrow().clone();
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            match tdlib::functions::get_markdown_text(text, client_id).await {
                                Ok(tdlib::enums::FormattedText::FormattedText(markdown_text)) => {
                                    if obj.imp().state.get() == ChatActionBarState::Editing(id)
                                        && obj.chat().map(|c| c.id()) == Some(chat_id)
                                        && *obj.imp().topic_id.borrow() == target_topic_id
                                    {
                                        obj.set_entry_text_silently(Some(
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
        let imp = self.imp();
        imp.is_loading_draft.set(false);
        imp.draft_load_generation
            .set(imp.draft_load_generation.get().wrapping_add(1));
        self.set_state(ChatActionBarState::Composing);
        self.set_entry_text_silently(None);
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
        let imp = self.imp();
        if *imp.topic_id.borrow() != topic_id {
            imp.is_loading_draft.set(false);
            imp.draft_load_generation
                .set(imp.draft_load_generation.get().wrapping_add(1));
            imp.topic_id.replace(topic_id);
        }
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
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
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

        if let Err(e) = tdlib::functions::send_message(
            target_chat_id,
            target_topic_id.clone(),
            reply_to,
            None,
            content,
            client_id,
        )
        .await
        {
            log::warn!("Error sending sticker: {:?}", e);
        } else if self.chat().map(|c| c.id()) == Some(target_chat_id)
            && *self.imp().topic_id.borrow() == target_topic_id
            && matches!(self.imp().state.get(), ChatActionBarState::Replying(_))
        {
            self.set_state(ChatActionBarState::Composing);
        }
    }

    async fn send_animation(&self, animation: tdlib::types::Animation) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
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

        if let Err(e) = tdlib::functions::send_message(
            target_chat_id,
            target_topic_id.clone(),
            reply_to,
            None,
            content,
            client_id,
        )
        .await
        {
            log::warn!("Error sending animation: {:?}", e);
        } else if self.chat().map(|c| c.id()) == Some(target_chat_id)
            && *self.imp().topic_id.borrow() == target_topic_id
            && matches!(self.imp().state.get(), ChatActionBarState::Replying(_))
        {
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
        let Some(chat) = self.chat() else {
            return;
        };
        let ChatActionBarState::Editing(message_id) = self.imp().state.get() else {
            return;
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();

        if let Some(message) = self.compose_text_message().await {
            let result = tdlib::functions::edit_message_text(
                target_chat_id,
                message_id,
                message,
                client_id,
            )
            .await;
            if let Err(e) = result {
                log::warn!("Error editing a text message: {:?}", e);
            }

            if self.chat().map(|c| c.id()) == Some(target_chat_id)
                && *self.imp().topic_id.borrow() == target_topic_id
            {
                self.cancel_action();
            }
        }
    }

    async fn send_text_message(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let target_reply_to = self.current_reply_to();
        let client_id = chat.session_().client_().id();

        if let Some(message) = self.compose_text_message().await {
            // Send the message
            let result = tdlib::functions::send_message(
                target_chat_id,
                target_topic_id.clone(),
                target_reply_to,
                None,
                message,
                client_id,
            )
            .await;
            if let Err(e) = result {
                log::warn!("Error sending a message: {:?}", e);
            }

            if self.chat().map(|c| c.id()) == Some(target_chat_id)
                && *self.imp().topic_id.borrow() == target_topic_id
            {
                self.reset();
            }
        }
    }

    fn is_chat_muted(&self) -> bool {
        let Some(chat) = self.chat() else {
            return false;
        };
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
        let Some(chat) = self.chat() else {
            return;
        };
        let mut notifications = chat.clone().notification_settings().0;
        let default = chat.session_().channel_chats_notification_settings().0;
        if default.mute_for == notifications.mute_for {
            notifications.use_default_mute_for = false;
            if notifications.mute_for == 0 {
                let now = glib::DateTime::now_utc()
                    .map(|dt| dt.to_unix() as i32)
                    .unwrap_or(0);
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
        if self.imp().is_loading_draft.get()
            || !can_send_messages(chat)
            || matches!(state, ChatActionBarState::Editing(_))
        {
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
        let topic_id = self.imp().topic_id.borrow().clone();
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

            if let Err(e) = tdlib::functions::set_chat_draft_message(
                chat_id,
                topic_id,
                draft_message,
                client_id,
            )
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
            if content.text.entities.is_empty() {
                imp.is_loading_draft.set(false);
                imp.draft_load_generation
                    .set(imp.draft_load_generation.get().wrapping_add(1));
                self.set_entry_text_silently(Some(model::BoxedFormattedText(content.text)));
            } else if let Some(chat) = self.chat() {
                let target_chat_id = chat.id();
                let target_topic_id = imp.topic_id.borrow().clone();
                let client_id = chat.session_().client_().id();
                let gen = imp.draft_load_generation.get().wrapping_add(1);
                imp.draft_load_generation.set(gen);
                imp.is_loading_draft.set(true);
                self.set_entry_text_silently(None);

                let fallback_text = content.text;
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result =
                            tdlib::functions::get_markdown_text(fallback_text.clone(), client_id)
                                .await;
                        let imp = obj.imp();
                        if imp.draft_load_generation.get() != gen
                            || obj.chat().map(|c| c.id()) != Some(target_chat_id)
                            || *imp.topic_id.borrow() != target_topic_id
                        {
                            return;
                        }
                        imp.is_loading_draft.set(false);
                        let formatted = match result {
                            Ok(tdlib::enums::FormattedText::FormattedText(markdown_text)) => {
                                markdown_text
                            }
                            Err(e) => {
                                log::warn!("Failed to get markdown text for draft: {e:?}");
                                fallback_text
                            }
                        };
                        obj.set_entry_text_silently(Some(model::BoxedFormattedText(formatted)));
                    }
                ));
            } else {
                imp.is_loading_draft.set(false);
                self.set_entry_text_silently(Some(model::BoxedFormattedText(content.text)));
            }
        } else {
            log::warn!(
                "Unexpected draft message type: {:?}",
                message.0.input_message_text
            );
            imp.is_loading_draft.set(false);
            self.set_entry_text_silently(None);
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
            let topic_id = imp.topic_id.borrow().clone();

            // Enable chat action cooldown right away
            imp.chat_action_in_cooldown.set(true);

            // Send typing action
            let result =
                tdlib::functions::send_chat_action(chat_id, topic_id, Some(action), client_id)
                    .await;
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
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let reply_to = self.imp().state.get().replying();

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

            if self.chat().map(|c| c.id()) != Some(target_chat_id) {
                return Ok(());
            }

            let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
                return Ok(());
            };
            let Some(path) = path.to_str().map(str::to_string) else {
                return Ok(());
            };
            let window = ui::SendMediaWindow::new(&parent, &chat, path, reply_to);
            window.set_topic_id(target_topic_id);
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

        imp.chat.set(chat);
        imp.topic_id.replace(None);
        imp.chat_action_in_cooldown.set(false);
        imp.is_loading_draft.set(false);
        imp.draft_load_generation
            .set(imp.draft_load_generation.get().wrapping_add(1));

        if let Some(chat) = chat {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }

            // Handle restriction_label caption
            let restriction_label_binding = expressions::restriction_expression(chat).bind(
                &*imp.restriction_label,
                "label",
                Some(chat),
            );

            bindings.push(restriction_label_binding);
        } else {
            self.reset();
        }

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
    pub(crate) fn clear_entry_and_reply(&self) {
        self.reset();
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
        let Some(chat) = self.chat() else {
            return Err(tdlib::types::Error {
                code: -1,
                message: "No chat is opened".into(),
            });
        };
        let target_chat_id = chat.id();
        let target_topic_id = self.imp().topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();
        let reply_to = self.current_reply_to();

        tdlib::functions::send_message(
            target_chat_id,
            target_topic_id.clone(),
            reply_to,
            None,
            content,
            client_id,
        )
        .await?;

        if self.chat().map(|c| c.id()) == Some(target_chat_id)
            && *self.imp().topic_id.borrow() == target_topic_id
            && matches!(self.imp().state.get(), ChatActionBarState::Replying(_))
        {
            self.set_state(ChatActionBarState::Composing);
        }
        Ok(())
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
