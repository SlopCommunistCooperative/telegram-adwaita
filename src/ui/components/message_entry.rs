use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use glib::clone;
use glib::subclass::Signal;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;

#[derive(Debug, Clone)]
pub(super) struct TrackedCustomEmoji {
    pub(super) start_mark: gtk::TextMark,
    pub(super) end_mark: gtk::TextMark,
    pub(super) custom_emoji_id: i64,
    pub(super) emoji: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CustomEmojiReplacement {
    marker: char,
    emoji: String,
    custom_emoji_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DelimiterTogglePlan {
    Wrap {
        start: i32,
        end: i32,
        select_start: i32,
        select_end: i32,
    },
    Unwrap {
        first_delete: (i32, i32),
        second_delete: (i32, i32),
        select_start: i32,
        select_end: i32,
    },
    InsertPair {
        pos: i32,
        cursor_pos: i32,
    },
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/components/message_entry.ui")]
    pub(crate) struct MessageEntry {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) formatted_text: RefCell<Option<model::BoxedFormattedText>>,
        pub(super) tracked_custom_emojis: RefCell<Vec<TrackedCustomEmoji>>,
        pub(super) suppress_buffer_changed: Cell<bool>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) placeholder: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) emoji_button: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) text_view: TemplateChild<gtk::TextView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageEntry {
        const NAME: &'static str = "PaplMessageEntry";
        type Type = super::MessageEntry;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageEntry {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("activate").build(),
                    Signal::builder("paste-clipboard").build(),
                    Signal::builder("emoji-button-press")
                        .param_types([gtk::Image::static_type()])
                        .build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecBoxed::builder::<model::BoxedFormattedText>("formatted-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecString::builder("placeholder-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "formatted-text" => obj.set_formatted_text(value.get().unwrap()),
                "placeholder-text" => obj.set_placeholder_text(value.get().unwrap()),
                "chat" => obj.set_chat(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "formatted-text" => obj.formatted_text().to_value(),
                "placeholder-text" => obj.placeholder_text().to_value(),
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.placeholder.connect_text_notify(clone!(
                #[weak]
                obj,
                move |_| obj.notify("placeholder-text")
            ));

            // Handle Enter / Ctrl+Enter and rich-text formatting shortcuts.
            let key_events = gtk::EventControllerKey::new();
            key_events.connect_key_pressed(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, key, _, modifier| obj.handle_key_pressed(key, modifier)
            ));
            self.text_view.add_controller(key_events);

            let press = gtk::GestureClick::new();
            press.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    obj.emit_by_name::<()>("emoji-button-press", &[&*obj.imp().emoji_button]);
                }
            ));
            self.emoji_button.add_controller(press);

            self.text_view.buffer().connect_changed(clone!(
                #[weak]
                obj,
                move |_| {
                    if !obj.imp().suppress_buffer_changed.get() {
                        obj.text_buffer_changed();
                    }
                }
            ));

            self.text_view.connect_paste_clipboard(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.emit_by_name::<()>("paste-clipboard", &[]);
                }
            ));
        }

        fn dispose(&self) {
            let buffer = self.text_view.buffer();
            for span in self.tracked_custom_emojis.borrow_mut().drain(..) {
                if !span.start_mark.is_deleted() {
                    buffer.delete_mark(&span.start_mark);
                }
                if !span.end_mark.is_deleted() {
                    buffer.delete_mark(&span.end_mark);
                }
            }
            self.overlay.unparent();
        }
    }

    impl WidgetImpl for MessageEntry {
        fn grab_focus(&self) -> bool {
            self.text_view.grab_focus()
        }
    }

    #[gtk::template_callbacks]
    impl MessageEntry {
        #[template_callback]
        fn on_gesture_click_pressed(gesture_click: &gtk::GestureClick) {
            gesture_click.set_state(gtk::EventSequenceState::Claimed);
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageEntry(ObjectSubclass<imp::MessageEntry>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageEntry {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn handle_key_pressed(
        &self,
        key: gdk::Key,
        modifier: gdk::ModifierType,
    ) -> glib::Propagation {
        let has_ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
        let has_shift = modifier.contains(gdk::ModifierType::SHIFT_MASK);
        let has_alt = modifier.contains(gdk::ModifierType::ALT_MASK);

        if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
            let send_with_ctrl = crate::application::send_with_ctrl_enter();
            let should_send = if send_with_ctrl {
                has_ctrl && !has_shift && !has_alt
            } else {
                !has_ctrl && !has_shift && !has_alt
            };

            if should_send {
                self.emit_by_name::<()>("activate", &[]);
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }

        let delimiter = if has_ctrl && !has_shift && !has_alt {
            match key {
                gdk::Key::b | gdk::Key::B => Some("**"),
                gdk::Key::i | gdk::Key::I => Some("__"),
                _ => None,
            }
        } else if has_ctrl && has_shift && !has_alt {
            match key {
                gdk::Key::m | gdk::Key::M => Some("`"),
                gdk::Key::p | gdk::Key::P => Some("||"),
                _ => None,
            }
        } else {
            None
        };

        if let Some(delim) = delimiter {
            self.toggle_markdown_delimiter(delim);
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    }

    fn toggle_markdown_delimiter(&self, delimiter: &str) {
        let buffer = self.imp().text_view.buffer();
        let text: String = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into();

        let (sel_start, sel_end) = if let Some((start, end)) = buffer.selection_bounds() {
            (start.offset(), end.offset())
        } else {
            let cursor = buffer.iter_at_mark(&buffer.get_insert()).offset();
            (cursor, cursor)
        };

        let plan = compute_delimiter_toggle_plan(&text, sel_start, sel_end, delimiter);
        buffer.begin_user_action();
        match plan {
            DelimiterTogglePlan::Wrap {
                start,
                end,
                select_start,
                select_end,
            } => {
                let mut end_iter = buffer.iter_at_offset(end);
                buffer.insert(&mut end_iter, delimiter);
                let mut start_iter = buffer.iter_at_offset(start);
                buffer.insert(&mut start_iter, delimiter);
                let sel_a = buffer.iter_at_offset(select_start);
                let sel_b = buffer.iter_at_offset(select_end);
                buffer.select_range(&sel_a, &sel_b);
            }
            DelimiterTogglePlan::Unwrap {
                first_delete: (d1_start, d1_end),
                second_delete: (d2_start, d2_end),
                select_start,
                select_end,
            } => {
                let mut a1 = buffer.iter_at_offset(d1_start);
                let mut b1 = buffer.iter_at_offset(d1_end);
                buffer.delete(&mut a1, &mut b1);
                let mut a2 = buffer.iter_at_offset(d2_start);
                let mut b2 = buffer.iter_at_offset(d2_end);
                buffer.delete(&mut a2, &mut b2);
                if select_start == select_end {
                    let cursor = buffer.iter_at_offset(select_start);
                    buffer.place_cursor(&cursor);
                } else {
                    let sel_a = buffer.iter_at_offset(select_start);
                    let sel_b = buffer.iter_at_offset(select_end);
                    buffer.select_range(&sel_a, &sel_b);
                }
            }
            DelimiterTogglePlan::InsertPair { pos, cursor_pos } => {
                let mut iter = buffer.iter_at_offset(pos);
                let pair = format!("{delimiter}{delimiter}");
                buffer.insert(&mut iter, &pair);
                let cursor = buffer.iter_at_offset(cursor_pos);
                buffer.place_cursor(&cursor);
            }
        }
        buffer.end_user_action();
    }

    fn text_buffer_changed(&self) {
        let imp = self.imp();
        let buffer = imp.text_view.buffer();
        let text: String = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into();

        if text.is_empty() {
            for span in imp.tracked_custom_emojis.borrow_mut().drain(..) {
                if !span.start_mark.is_deleted() {
                    buffer.delete_mark(&span.start_mark);
                }
                if !span.end_mark.is_deleted() {
                    buffer.delete_mark(&span.end_mark);
                }
            }
            imp.formatted_text.replace(None);
            imp.placeholder.set_visible(true);
        } else {
            let entities = self.collect_valid_custom_emoji_entities(&buffer, &text);
            let formatted_text = tdlib::types::FormattedText { text, entities };
            imp.formatted_text
                .replace(Some(model::BoxedFormattedText(formatted_text)));

            imp.placeholder.set_visible(false);
        }

        self.notify("formatted-text");
    }

    fn collect_valid_custom_emoji_entities(
        &self,
        buffer: &gtk::TextBuffer,
        text: &str,
    ) -> Vec<tdlib::types::TextEntity> {
        let mut char_to_utf16 = Vec::new();
        let mut char_to_byte = Vec::new();
        let mut u16_pos = 0i32;
        for (byte_idx, ch) in text.char_indices() {
            char_to_utf16.push(u16_pos);
            char_to_byte.push(byte_idx);
            u16_pos += ch.len_utf16() as i32;
        }
        char_to_utf16.push(u16_pos);
        char_to_byte.push(text.len());

        let mut entities = Vec::new();
        let mut tracked = self.imp().tracked_custom_emojis.borrow_mut();
        tracked.retain(|span| {
            if span.start_mark.is_deleted() || span.end_mark.is_deleted() {
                return false;
            }
            let start_char = buffer.iter_at_mark(&span.start_mark).offset();
            let end_char = buffer.iter_at_mark(&span.end_mark).offset();
            if start_char < 0 || end_char <= start_char {
                if !span.start_mark.is_deleted() {
                    buffer.delete_mark(&span.start_mark);
                }
                if !span.end_mark.is_deleted() {
                    buffer.delete_mark(&span.end_mark);
                }
                return false;
            }
            let start_idx = start_char as usize;
            let end_idx = end_char as usize;
            if end_idx >= char_to_byte.len() {
                buffer.delete_mark(&span.start_mark);
                buffer.delete_mark(&span.end_mark);
                return false;
            }
            let slice = &text[char_to_byte[start_idx]..char_to_byte[end_idx]];
            if slice != span.emoji {
                buffer.delete_mark(&span.start_mark);
                buffer.delete_mark(&span.end_mark);
                return false;
            }
            let offset = char_to_utf16[start_idx];
            let length = char_to_utf16[end_idx] - offset;
            if length > 0 {
                entities.push(tdlib::types::TextEntity {
                    offset,
                    length,
                    r#type: tdlib::enums::TextEntityType::CustomEmoji(
                        tdlib::types::TextEntityTypeCustomEmoji {
                            custom_emoji_id: span.custom_emoji_id,
                        },
                    ),
                });
            }
            true
        });

        entities.sort_by_key(|e| (e.offset, e.length));
        entities
    }

    /// Insert text inside the message entry at the cursor position,
    /// deleting eventual selected text.
    pub(crate) fn insert_at_cursor(&self, text: &str) {
        let buffer = self.imp().text_view.buffer();
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        buffer.insert_at_cursor(text);
        buffer.end_user_action();
    }

    /// Insert a custom emoji fallback string at the cursor position while
    /// tracking its `custom_emoji_id` across subsequent edits and Markdown parsing.
    pub(crate) fn insert_custom_emoji(&self, custom_emoji_id: i64, emoji: &str) {
        if emoji.is_empty() {
            return;
        }
        let imp = self.imp();
        let buffer = imp.text_view.buffer();
        imp.suppress_buffer_changed.set(true);
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        let char_count = emoji.chars().count() as i32;
        buffer.insert_at_cursor(emoji);
        let end_iter = buffer.iter_at_mark(&buffer.get_insert());
        let mut start_iter = end_iter;
        start_iter.backward_chars(char_count);
        let start_mark = buffer.create_mark(None, &start_iter, false);
        let end_mark = buffer.create_mark(None, &end_iter, true);
        imp.tracked_custom_emojis.borrow_mut().push(TrackedCustomEmoji {
            start_mark,
            end_mark,
            custom_emoji_id,
            emoji: emoji.to_owned(),
        });
        buffer.end_user_action();
        imp.suppress_buffer_changed.set(false);
        self.text_buffer_changed();
    }

    pub(crate) fn formatted_text(&self) -> Option<model::BoxedFormattedText> {
        self.imp().formatted_text.borrow().clone()
    }

    pub(crate) fn set_formatted_text(&self, formatted_text: Option<model::BoxedFormattedText>) {
        if self.formatted_text() == formatted_text {
            return;
        }

        let imp = self.imp();
        let buffer = imp.text_view.buffer();
        imp.suppress_buffer_changed.set(true);

        for span in imp.tracked_custom_emojis.borrow_mut().drain(..) {
            if !span.start_mark.is_deleted() {
                buffer.delete_mark(&span.start_mark);
            }
            if !span.end_mark.is_deleted() {
                buffer.delete_mark(&span.end_mark);
            }
        }

        let (text, entities) = formatted_text
            .map(|f| (f.0.text, f.0.entities))
            .unwrap_or_default();
        buffer.set_text(&text);

        if !entities.is_empty() && !text.is_empty() {
            let mut utf16_to_char = Vec::new();
            for (char_idx, ch) in text.chars().enumerate() {
                for _ in 0..ch.len_utf16() {
                    utf16_to_char.push(char_idx as i32);
                }
            }
            utf16_to_char.push(text.chars().count() as i32);
            let total_u16 = utf16_to_char.len() - 1;

            let mut tracked = imp.tracked_custom_emojis.borrow_mut();
            for entity in entities {
                if let tdlib::enums::TextEntityType::CustomEmoji(data) = entity.r#type {
                    if entity.offset < 0 || entity.length <= 0 {
                        continue;
                    }
                    let start_u16 = entity.offset as usize;
                    if start_u16 >= total_u16 {
                        continue;
                    }
                    let end_u16 = start_u16.saturating_add(entity.length as usize).min(total_u16);
                    let start_char = utf16_to_char[start_u16];
                    let end_char = utf16_to_char[end_u16];
                    if end_char <= start_char {
                        continue;
                    }
                    let start_iter = buffer.iter_at_offset(start_char);
                    let end_iter = buffer.iter_at_offset(end_char);
                    let emoji = buffer.text(&start_iter, &end_iter, true).to_string();
                    let start_mark = buffer.create_mark(None, &start_iter, false);
                    let end_mark = buffer.create_mark(None, &end_iter, true);
                    tracked.push(TrackedCustomEmoji {
                        start_mark,
                        end_mark,
                        custom_emoji_id: data.custom_emoji_id,
                        emoji,
                    });
                }
            }
        }

        imp.suppress_buffer_changed.set(false);
        self.text_buffer_changed();
    }

    /// Parses Markdown formatting via TDLib while preserving tracked `CustomEmoji`
    /// entities across delimiter removal and UTF-16 offset shifts.
    pub(crate) async fn parse_formatted_markdown(
        chat: &model::Chat,
        text: tdlib::types::FormattedText,
    ) -> tdlib::types::FormattedText {
        let (masked_input, replacements) = prepare_markdown_with_custom_emojis(&text);
        match chat.parse_markdown(masked_input).await {
            Ok(parsed) => restore_custom_emojis_after_markdown(parsed, &replacements),
            Err(_) => text,
        }
    }

    pub(crate) async fn as_markdown(&self) -> Option<tdlib::types::FormattedText> {
        let text = self.imp().formatted_text.borrow().clone().map(|f| f.0)?;
        let Some(chat) = self.chat() else {
            return Some(text);
        };

        Some(Self::parse_formatted_markdown(&chat, text).await)
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<model::Chat>) {
        if self.chat() == chat {
            return;
        }

        self.imp().chat.set(chat.as_ref());
        self.notify("chat");
    }

    pub(crate) fn connect_formatted_text_notify<F: Fn(&Self, &glib::ParamSpec) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_notify_local(Some("formatted-text"), f)
    }

    pub(crate) fn placeholder_text(&self) -> Option<glib::GString> {
        self.imp().placeholder.text()
    }

    pub(crate) fn set_placeholder_text(&self, placeholder_text: Option<&str>) {
        self.imp().placeholder.set_text(placeholder_text);
    }

    pub(crate) fn connect_activate<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("activate", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);

            None
        })
    }

    pub(crate) fn connect_paste_clipboard<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("paste-clipboard", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);

            None
        })
    }

    pub(crate) fn connect_emoji_button_press<F: Fn(&Self, gtk::Image) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("emoji-button-press", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let button = values[1].get::<gtk::Image>().unwrap();
            f(&obj, button);

            None
        })
    }

    pub(crate) fn set_emoji_picker_active(&self, active: bool) {
        let icon = if active {
            "tg-emoji-filled-symbolic"
        } else {
            "tg-emoji-symbolic"
        };
        let btn = &self.imp().emoji_button;
        btn.set_icon_name(Some(icon));
        if active {
            btn.add_css_class("accent");
        } else {
            btn.remove_css_class("accent");
        }
    }

    #[cfg(feature = "showcase")]
    pub(crate) fn emoji_button(&self) -> gtk::Image {
        self.imp().emoji_button.get()
    }

    pub(crate) fn delete_before_cursor(&self) {
        let buffer = self.imp().text_view.buffer();
        if buffer.delete_selection(true, true) {
            return;
        }
        let mut end = buffer.iter_at_offset(buffer.cursor_position());
        let mut start = end;
        if start.backward_cursor_position() {
            buffer.delete(&mut start, &mut end);
        }
    }
}

impl Default for MessageEntry {
    fn default() -> Self {
        Self::new()
    }
}

fn compute_delimiter_toggle_plan(
    text: &str,
    sel_start: i32,
    sel_end: i32,
    delimiter: &str,
) -> DelimiterTogglePlan {
    let mut char_to_byte = Vec::new();
    for (byte_idx, _) in text.char_indices() {
        char_to_byte.push(byte_idx);
    }
    char_to_byte.push(text.len());
    let total_chars = (char_to_byte.len() - 1) as i32;
    let delim_chars = delimiter.chars().count() as i32;

    let start = sel_start.min(sel_end).clamp(0, total_chars);
    let end = sel_start.max(sel_end).clamp(0, total_chars);

    if start != end {
        let s = start as usize;
        let e = end as usize;
        let d = delim_chars as usize;
        let selected = &text[char_to_byte[s]..char_to_byte[e]];
        if e - s >= 2 * d && selected.starts_with(delimiter) && selected.ends_with(delimiter) {
            return DelimiterTogglePlan::Unwrap {
                first_delete: (end - delim_chars, end),
                second_delete: (start, start + delim_chars),
                select_start: start,
                select_end: end - 2 * delim_chars,
            };
        }
        if start >= delim_chars && end + delim_chars <= total_chars {
            let before = &text[char_to_byte[s - d]..char_to_byte[s]];
            let after = &text[char_to_byte[e]..char_to_byte[e + d]];
            if before == delimiter && after == delimiter {
                return DelimiterTogglePlan::Unwrap {
                    first_delete: (end, end + delim_chars),
                    second_delete: (start - delim_chars, start),
                    select_start: start - delim_chars,
                    select_end: end - delim_chars,
                };
            }
        }
        DelimiterTogglePlan::Wrap {
            start,
            end,
            select_start: start + delim_chars,
            select_end: end + delim_chars,
        }
    } else {
        let pos = start;
        let p = pos as usize;
        let d = delim_chars as usize;
        if pos >= delim_chars && pos + delim_chars <= total_chars {
            let before = &text[char_to_byte[p - d]..char_to_byte[p]];
            let after = &text[char_to_byte[p]..char_to_byte[p + d]];
            if before == delimiter && after == delimiter {
                return DelimiterTogglePlan::Unwrap {
                    first_delete: (pos, pos + delim_chars),
                    second_delete: (pos - delim_chars, pos),
                    select_start: pos - delim_chars,
                    select_end: pos - delim_chars,
                };
            }
        }
        DelimiterTogglePlan::InsertPair {
            pos,
            cursor_pos: pos + delim_chars,
        }
    }
}

fn prepare_markdown_with_custom_emojis(
    formatted: &tdlib::types::FormattedText,
) -> (tdlib::types::FormattedText, Vec<CustomEmojiReplacement>) {
    let text = &formatted.text;
    let mut custom_spans: Vec<(usize, usize, i64)> = Vec::new();

    if formatted.entities.iter().any(|e| {
        matches!(e.r#type, tdlib::enums::TextEntityType::CustomEmoji(_))
    }) {
        let mut utf16_to_byte = Vec::new();
        for (byte_idx, ch) in text.char_indices() {
            for _ in 0..ch.len_utf16() {
                utf16_to_byte.push(byte_idx);
            }
        }
        let total_u16 = utf16_to_byte.len();
        utf16_to_byte.push(text.len());

        for entity in &formatted.entities {
            if let tdlib::enums::TextEntityType::CustomEmoji(data) = &entity.r#type {
                if entity.offset < 0 || entity.length <= 0 {
                    continue;
                }
                let start_u16 = entity.offset as usize;
                if start_u16 >= total_u16 {
                    continue;
                }
                let end_u16 = start_u16.saturating_add(entity.length as usize).min(total_u16);
                let byte_start = utf16_to_byte[start_u16];
                let byte_end = utf16_to_byte[end_u16];
                if byte_end > byte_start {
                    custom_spans.push((byte_start, byte_end, data.custom_emoji_id));
                }
            }
        }
    }

    if custom_spans.is_empty() {
        return (
            tdlib::types::FormattedText {
                text: text.clone(),
                entities: Vec::new(),
            },
            Vec::new(),
        );
    }

    custom_spans.sort_by_key(|(start, end, _)| (*start, *end));

    let mut masked = String::with_capacity(text.len());
    let mut replacements = Vec::with_capacity(custom_spans.len());
    let mut cursor = 0usize;
    let mut next_marker_cp = 0xF0000u32;

    for (start, end, custom_emoji_id) in custom_spans {
        if start < cursor {
            continue;
        }
        let mut marker = None;
        while next_marker_cp <= 0xFFFFD {
            if let Some(ch) = char::from_u32(next_marker_cp) {
                next_marker_cp += 1;
                if !text.contains(ch) {
                    marker = Some(ch);
                    break;
                }
            } else {
                next_marker_cp += 1;
            }
        }
        let Some(marker) = marker else {
            continue;
        };

        masked.push_str(&text[cursor..start]);
        masked.push(marker);
        replacements.push(CustomEmojiReplacement {
            marker,
            emoji: text[start..end].to_owned(),
            custom_emoji_id,
        });
        cursor = end;
    }
    masked.push_str(&text[cursor..]);

    (
        tdlib::types::FormattedText {
            text: masked,
            entities: Vec::new(),
        },
        replacements,
    )
}

fn restore_custom_emojis_after_markdown(
    mut parsed: tdlib::types::FormattedText,
    replacements: &[CustomEmojiReplacement],
) -> tdlib::types::FormattedText {
    if replacements.is_empty() {
        return parsed;
    }

    for rep in replacements {
        let Some(byte_pos) = parsed.text.find(rep.marker) else {
            continue;
        };
        let pos_u16 = parsed.text[..byte_pos].encode_utf16().count() as i32;
        let marker_u16 = rep.marker.len_utf16() as i32;
        let emoji_u16 = rep.emoji.encode_utf16().count() as i32;
        let delta = emoji_u16 - marker_u16;

        let marker_len_utf8 = rep.marker.len_utf8();
        parsed
            .text
            .replace_range(byte_pos..byte_pos + marker_len_utf8, &rep.emoji);

        if delta != 0 {
            for entity in &mut parsed.entities {
                if entity.offset > pos_u16 {
                    entity.offset += delta;
                } else if entity.offset <= pos_u16
                    && entity.offset + entity.length >= pos_u16 + marker_u16
                {
                    entity.length += delta;
                }
            }
        }

        parsed.entities.push(tdlib::types::TextEntity {
            offset: pos_u16,
            length: emoji_u16,
            r#type: tdlib::enums::TextEntityType::CustomEmoji(
                tdlib::types::TextEntityTypeCustomEmoji {
                    custom_emoji_id: rep.custom_emoji_id,
                },
            ),
        });
    }

    parsed
        .entities
        .sort_by_key(|e| (e.offset, std::cmp::Reverse(e.length)));
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdlib::enums::TextEntityType;
    use tdlib::types::{FormattedText, TextEntity, TextEntityTypeCustomEmoji};

    #[test]
    fn delimiter_toggle_wraps_and_unwraps_cyrillic_and_emoji() {
        // "Привет 🔥 мир": chars = 6 + 1 + 1 + 1 + 3 = 12
        let text = "Привет 🔥 мир";
        let wrap = compute_delimiter_toggle_plan(text, 7, 12, "**");
        assert_eq!(
            wrap,
            DelimiterTogglePlan::Wrap {
                start: 7,
                end: 12,
                select_start: 9,
                select_end: 14,
            }
        );

        let wrapped = "Привет **🔥 мир**";
        let unwrap_outer = compute_delimiter_toggle_plan(wrapped, 9, 14, "**");
        assert_eq!(
            unwrap_outer,
            DelimiterTogglePlan::Unwrap {
                first_delete: (14, 16),
                second_delete: (7, 9),
                select_start: 7,
                select_end: 12,
            }
        );

        let unwrap_inner = compute_delimiter_toggle_plan(wrapped, 7, 16, "**");
        assert_eq!(
            unwrap_inner,
            DelimiterTogglePlan::Unwrap {
                first_delete: (14, 16),
                second_delete: (7, 9),
                select_start: 7,
                select_end: 12,
            }
        );

        let empty_cursor = compute_delimiter_toggle_plan("ab", 1, 1, "||");
        assert_eq!(
            empty_cursor,
            DelimiterTogglePlan::InsertPair {
                pos: 1,
                cursor_pos: 3,
            }
        );
    }

    #[test]
    fn custom_emoji_utf16_merge_with_cyrillic_and_multibyte_emojis() {
        // "Привет **🔥 и ⭐** пока"
        // UTF-16 offsets in original:
        // "Привет **" = 9
        // "🔥" = offset 9, len 2
        // " и " = 3 (ends at 14)
        // "⭐" = offset 14, len 1
        // "** пока" = 7
        let original = FormattedText {
            text: "Привет **🔥 и ⭐** пока".to_string(),
            entities: vec![
                TextEntity {
                    offset: 9,
                    length: 2,
                    r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                        custom_emoji_id: 101,
                    }),
                },
                TextEntity {
                    offset: 14,
                    length: 1,
                    r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                        custom_emoji_id: 202,
                    }),
                },
            ],
        };

        let (masked, replacements) = prepare_markdown_with_custom_emojis(&original);
        assert_eq!(replacements.len(), 2);
        assert_eq!(
            masked.text,
            format!(
                "Привет **{} и {}** пока",
                replacements[0].marker, replacements[1].marker
            )
        );

        // Simulate TDLib parse_markdown stripping "**" and emitting Bold over the markers:
        // "Привет " (7) + marker0 (2) + " и " (3) + marker1 (2) + " пока" (5)
        let tdlib_parsed = FormattedText {
            text: format!(
                "Привет {} и {} пока",
                replacements[0].marker, replacements[1].marker
            ),
            entities: vec![TextEntity {
                offset: 7,
                length: 7,
                r#type: TextEntityType::Bold,
            }],
        };

        let merged = restore_custom_emojis_after_markdown(tdlib_parsed, &replacements);
        assert_eq!(merged.text, "Привет 🔥 и ⭐ пока");
        assert_eq!(
            merged.entities,
            vec![
                TextEntity {
                    offset: 7,
                    length: 6, // "🔥" (2) + " и " (3) + "⭐" (1)
                    r#type: TextEntityType::Bold,
                },
                TextEntity {
                    offset: 7,
                    length: 2,
                    r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                        custom_emoji_id: 101,
                    }),
                },
                TextEntity {
                    offset: 12,
                    length: 1,
                    r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                        custom_emoji_id: 202,
                    }),
                },
            ]
        );
    }

    #[test]
    fn custom_emoji_zwj_sequence_shifts_subsequent_entities() {
        // "👨‍👩‍👧‍👦" is 11 UTF-16 code units; marker is 2 UTF-16 code units -> delta = +9
        let original = FormattedText {
            text: "👨‍👩‍👧‍👦 Привет **мир**".to_string(),
            entities: vec![TextEntity {
                offset: 0,
                length: 11,
                r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                    custom_emoji_id: 777,
                }),
            }],
        };

        let (masked, replacements) = prepare_markdown_with_custom_emojis(&original);
        assert_eq!(replacements.len(), 1);
        let marker = replacements[0].marker;
        assert_eq!(masked.text, format!("{marker} Привет **мир**"));

        // Simulated TDLib parse_markdown: marker (2) + " Привет " (8) = 10 -> "мир" at 10..13
        let tdlib_parsed = FormattedText {
            text: format!("{marker} Привет мир"),
            entities: vec![TextEntity {
                offset: 10,
                length: 3,
                r#type: TextEntityType::Bold,
            }],
        };

        let merged = restore_custom_emojis_after_markdown(tdlib_parsed, &replacements);
        assert_eq!(merged.text, "👨‍👩‍👧‍👦 Привет мир");
        assert_eq!(
            merged.entities,
            vec![
                TextEntity {
                    offset: 0,
                    length: 11,
                    r#type: TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                        custom_emoji_id: 777,
                    }),
                },
                TextEntity {
                    offset: 19, // 11 + 8 (" Привет ")
                    length: 3,
                    r#type: TextEntityType::Bold,
                },
            ]
        );
    }
}
