use std::future::Future;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::OnceLock;

use gettextrs::gettext;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use image::io::Reader as ImageReader;
use regex::Regex;
use thiserror::Error;

use crate::config;
use crate::APPLICATION_OPTS;
use crate::TEMP_DIR;

fn protocol_re() -> &'static Regex {
    static PROTOCOL_RE: OnceLock<Regex> = OnceLock::new();
    PROTOCOL_RE.get_or_init(|| Regex::new(r"^\w+://").unwrap())
}

#[derive(Debug)]
pub(crate) struct PaperPlaneSettings(gio::Settings);

impl Default for PaperPlaneSettings {
    fn default() -> Self {
        Self(gio::Settings::new(config::APP_ID))
    }
}

impl Deref for PaperPlaneSettings {
    type Target = gio::Settings;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
        .replace('"', "&quot;")
}

/// Replace variables in the given string with the given dictionary.
///
/// The expected format to replace is `{name}`, where `name` is the first string
/// in the dictionary entry tuple.
// Function taken from Fractal: https://gitlab.gnome.org/GNOME/fractal/-/blob/main/src/utils.rs
pub(crate) fn freplace(s: String, args: &[(&str, &str)]) -> String {
    let mut s = s;
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

pub(crate) fn linkify(text: &str) -> String {
    if !protocol_re().is_match(text) {
        format!("http://{text}")
    } else {
        text.to_string()
    }
}

fn entity_tags(
    raw_text: &str,
    entity: &tdlib::enums::TextEntityType,
    include_header: bool,
) -> (&'static str, String, &'static str) {
    use tdlib::enums::TextEntityType::*;

    match entity {
        Url => (
            "",
            format!("<a href='{}'>", escape(&linkify(raw_text))),
            "</a>",
        ),
        EmailAddress => ("", format!("<a href='mailto:{}'>", escape(raw_text)), "</a>"),
        PhoneNumber => ("", format!("<a href='tel:{}'>", escape(raw_text)), "</a>"),
        TextUrl(data) => ("", format!("<a href='{}'>", escape(&data.url)), "</a>"),
        MentionName(data) => (
            "",
            format!("<a href='tg://user?id={}'>", data.user_id),
            "</a>",
        ),
        Mention => (
            "",
            format!(
                "<a href='tg://resolve?domain={}'>",
                escape(raw_text.trim_start_matches('@'))
            ),
            "</a>",
        ),
        Hashtag | Cashtag => ("", format!("<a href='tg://search?query={}'>", escape(raw_text)), "</a>"),
        BotCommand => (
            "",
            format!("<a href='tg://bot_command?command={}'>", escape(raw_text)),
            "</a>",
        ),
        BankCardNumber => (
            "",
            format!("<a href='tg://bank_card?number={}'>", escape(raw_text)),
            "</a>",
        ),
        MediaTimestamp(data) => (
            "",
            format!("<a href='tg://timestamp?t={}'>", data.media_timestamp),
            "</a>",
        ),
        Bold => ("<b>", String::new(), "</b>"),
        Italic => ("<i>", String::new(), "</i>"),
        Underline => ("<u>", String::new(), "</u>"),
        Strikethrough => ("<s>", String::new(), "</s>"),
        Spoiler => (
            "<span background='#777777' foreground='#777777'>",
            String::new(),
            "</span>",
        ),
        Code | Pre => ("<tt>", String::new(), "</tt>"),
        PreCode(data) => {
            if include_header && !data.language.is_empty() {
                (
                    "",
                    format!(
                        "<span size='small' alpha='65%'><tt>{}</tt></span>\n<tt>",
                        escape(&data.language)
                    ),
                    "</tt>",
                )
            } else {
                ("<tt>", String::new(), "</tt>")
            }
        }
        BlockQuote | ExpandableBlockQuote => {
            ("<span style='italic' alpha='85%'>▎ ", String::new(), "</span>")
        }
        CustomEmoji(_) => ("", String::new(), ""),
    }
}

pub(crate) fn convert_to_markup(text: String, entity: &tdlib::enums::TextEntityType) -> String {
    use tdlib::enums::TextEntityType::*;

    let (static_open, dyn_open, close) = match entity {
        Url => ("", format!("<a href='{}'>", linkify(&text)), "</a>"),
        EmailAddress => ("", format!("<a href='mailto:{text}'>"), "</a>"),
        PhoneNumber => ("", format!("<a href='tel:{text}'>"), "</a>"),
        Mention => (
            "",
            format!(
                "<a href='tg://resolve?domain={}'>",
                text.trim_start_matches('@')
            ),
            "</a>",
        ),
        Hashtag | Cashtag => ("", format!("<a href='tg://search?query={text}'>"), "</a>"),
        BotCommand => (
            "",
            format!("<a href='tg://bot_command?command={text}'>"),
            "</a>",
        ),
        BankCardNumber => (
            "",
            format!("<a href='tg://bank_card?number={text}'>"),
            "</a>",
        ),
        BlockQuote | ExpandableBlockQuote => {
            let quoted = text.replace('\n', "\n▎ ");
            return format!("<span style='italic' alpha='85%'>▎ {quoted}</span>");
        }
        _ => entity_tags(&text, entity, true),
    };

    if static_open.is_empty() && dyn_open.is_empty() && close.is_empty() {
        text
    } else if dyn_open.is_empty() {
        format!("{static_open}{text}{close}")
    } else {
        format!("{dyn_open}{text}{close}")
    }
}

pub(crate) fn parse_formatted_text(formatted_text: tdlib::types::FormattedText) -> String {
    let text = &formatted_text.text;
    if formatted_text.entities.is_empty() {
        return escape(text);
    }

    // Build a UTF-16 code-unit -> UTF-8 byte offset table so TDLib UTF-16 entity
    // offsets map accurately across surrogate pairs (e.g. emojis).
    let mut utf16_to_byte = Vec::new();
    for (byte_idx, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            utf16_to_byte.push(byte_idx);
        }
    }
    let total_utf16 = utf16_to_byte.len();
    utf16_to_byte.push(text.len());

    #[derive(Clone)]
    struct ResolvedEntity<'a> {
        start: usize,
        end: usize,
        entity: &'a tdlib::enums::TextEntityType,
    }

    let mut entities: Vec<ResolvedEntity<'_>> = formatted_text
        .entities
        .iter()
        .filter_map(|e| {
            if e.length <= 0 || e.offset < 0 {
                return None;
            }
            let start_u16 = e.offset as usize;
            if start_u16 >= total_utf16 {
                return None;
            }
            let end_u16 = start_u16.saturating_add(e.length as usize).min(total_utf16);
            let start = utf16_to_byte[start_u16];
            let end = utf16_to_byte[end_u16];
            if start >= end {
                return None;
            }
            Some(ResolvedEntity {
                start,
                end,
                entity: &e.r#type,
            })
        })
        .collect();

    if entities.is_empty() {
        return escape(text);
    }

    // Sort by start ascending, then end descending so outer entities open first.
    entities.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));

    let mut boundaries: Vec<usize> = Vec::with_capacity(entities.len() * 2 + 2);
    boundaries.push(0);
    boundaries.push(text.len());
    for e in &entities {
        boundaries.push(e.start);
        boundaries.push(e.end);
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let mut output = String::with_capacity(text.len() + entities.len() * 16);
    let mut active: Vec<(usize, usize, &tdlib::enums::TextEntityType)> = Vec::new();
    let mut next_entity = 0;

    let push_open = |out: &mut String,
                     start: usize,
                     end: usize,
                     entity: &tdlib::enums::TextEntityType,
                     include_header: bool| {
        let raw = &text[start..end];
        let (static_open, dyn_open, _) = entity_tags(raw, entity, include_header);
        out.push_str(static_open);
        out.push_str(&dyn_open);
    };

    let push_close = |out: &mut String,
                      start: usize,
                      end: usize,
                      entity: &tdlib::enums::TextEntityType| {
        let raw = &text[start..end];
        let (_, _, close) = entity_tags(raw, entity, false);
        out.push_str(close);
    };

    for window in boundaries.windows(2) {
        let seg_start = window[0];
        let seg_end = window[1];

        // Close any active entities that ended at or before `seg_start`.
        // If an entity ends beneath newer active entities (partial overlap),
        // close the inner ones first and reopen them afterward to keep XML valid.
        while let Some(pos) = active.iter().rposition(|(_, end, _)| *end <= seg_start) {
            let mut reopen = Vec::new();
            while active.len() - 1 > pos {
                let item = active.pop().unwrap();
                push_close(&mut output, item.0, item.1, item.2);
                reopen.push(item);
            }
            let finished = active.pop().unwrap();
            push_close(&mut output, finished.0, finished.1, finished.2);

            for item in reopen.into_iter().rev() {
                // Reopen without repeating PreCode header or BlockQuote prefix.
                let is_quote = matches!(
                    item.2,
                    tdlib::enums::TextEntityType::BlockQuote
                        | tdlib::enums::TextEntityType::ExpandableBlockQuote
                );
                if is_quote {
                    output.push_str("<span style='italic' alpha='85%'>");
                } else {
                    push_open(&mut output, item.0, item.1, item.2, false);
                }
                active.push(item);
            }
        }

        // Open entities starting at `seg_start`.
        while next_entity < entities.len() && entities[next_entity].start == seg_start {
            let e = &entities[next_entity];
            push_open(&mut output, e.start, e.end, e.entity, true);
            active.push((e.start, e.end, e.entity));
            next_entity += 1;
        }

        if seg_start < seg_end {
            let escaped = escape(&text[seg_start..seg_end]);
            let in_quote = active.iter().any(|(_, _, t)| {
                matches!(
                    t,
                    tdlib::enums::TextEntityType::BlockQuote
                        | tdlib::enums::TextEntityType::ExpandableBlockQuote
                )
            });
            if in_quote {
                output.push_str(&escaped.replace('\n', "\n▎ "));
            } else {
                output.push_str(&escaped);
            }
        }
    }

    // Close any remaining active entities at end of string.
    while let Some(item) = active.pop() {
        push_close(&mut output, item.0, item.1, item.2);
    }

    output
}

pub(crate) fn human_friendly_duration(mut seconds: i32) -> String {
    let hours = seconds / (60 * 60);
    if hours > 0 {
        seconds %= 60 * 60;
        let minutes = seconds / 60;
        if minutes > 0 {
            seconds %= 60;
            crate::gettext_fmt!("{} h {} min {} s", hours, minutes, seconds)
        } else {
            crate::gettext_fmt!("{} h {} s", hours, seconds)
        }
    } else {
        let minutes = seconds / 60;
        if minutes > 0 {
            seconds %= 60;
            if seconds > 0 {
                crate::gettext_fmt!("{} min {} s", minutes, seconds)
            } else {
                crate::gettext_fmt!("{} min", minutes)
            }
        } else {
            crate::gettext_fmt!("{} s", seconds)
        }
    }
}

/// Returns the Paper Plane data directory (e.g. /home/bob/.local/share/paper-plane).
pub(crate) fn data_dir() -> &'static PathBuf {
    &APPLICATION_OPTS.get().unwrap().data_dir
}

/// Returns the Paper Plane temp directory (e.g. /tmp/paper-plane2-0).
pub(crate) fn temp_dir() -> Option<&'static PathBuf> {
    TEMP_DIR.get()
}

/// Spawn a future on the default `MainContext`
pub(crate) fn spawn<F: Future<Output = ()> + 'static>(fut: F) {
    let ctx = glib::MainContext::default();
    ctx.spawn_local(fut);
}

#[derive(Error, Debug)]
pub(crate) enum DecodeError {
    #[error("I/O error: {0:?}")]
    IoError(std::io::Error),
    #[error("Image decoding error: {0:?}")]
    ImageError(image::error::ImageError),
}

pub(crate) fn decode_image_from_path_scaled(
    path: &str,
    max_size: u32,
) -> Result<gdk::MemoryTexture, DecodeError> {
    use image::DynamicImage::*;

    let mut dynamic_image = ImageReader::open(path)
        .map_err(DecodeError::IoError)?
        .with_guessed_format()
        .map_err(DecodeError::IoError)?
        .decode()
        .map_err(DecodeError::ImageError)?;

    if max_size > 0 && (dynamic_image.width() > max_size || dynamic_image.height() > max_size) {
        dynamic_image = dynamic_image.resize(
            max_size,
            max_size,
            image::imageops::FilterType::Triangle,
        );
    }

    let (memory_format, layout, data) = match dynamic_image {
        ImageLuma8(_) => {
            let buffer = dynamic_image.to_rgb8();
            (
                gdk::MemoryFormat::R8g8b8,
                buffer.sample_layout(),
                buffer.into_raw(),
            )
        }
        ImageLumaA8(_) => {
            let buffer = dynamic_image.to_rgba8();
            (
                gdk::MemoryFormat::R8g8b8a8,
                buffer.sample_layout(),
                buffer.into_raw(),
            )
        }
        ImageRgb8(buffer) => (
            gdk::MemoryFormat::R8g8b8,
            buffer.sample_layout(),
            buffer.into_raw(),
        ),
        ImageRgba8(buffer) => (
            gdk::MemoryFormat::R8g8b8a8,
            buffer.sample_layout(),
            buffer.into_raw(),
        ),
        other => {
            let buffer = other.to_rgba8();
            (
                gdk::MemoryFormat::R8g8b8a8,
                buffer.sample_layout(),
                buffer.into_raw(),
            )
        }
    };

    let bytes = glib::Bytes::from_owned(data);
    let texture = gdk::MemoryTexture::new(
        layout.width as i32,
        layout.height as i32,
        memory_format,
        &bytes,
        layout.height_stride,
    );

    Ok(texture)
}

pub(crate) fn show_toast<W: IsA<gtk::Widget>>(widget: &W, title: impl Into<glib::GString>) {
    if let Some(overlay) = widget
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
    {
        overlay.add_toast(
            adw::Toast::builder()
                .title(title)
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }
}

pub(crate) fn ancestor<W: IsA<gtk::Widget>, T: IsA<gtk::Widget>>(widget: &W) -> T {
    widget
        .ancestor(T::static_type())
        .and_downcast::<T>()
        .unwrap()
}

pub(crate) fn unparent_children<W: IsA<gtk::Widget>>(widget: &W) {
    let mut child = widget.first_child();
    while let Some(child_) = child {
        child = child_.next_sibling();
        child_.unparent();
    }
}

pub(crate) struct ChildIter(Option<gtk::Widget>);
impl From<&gtk::Widget> for ChildIter {
    fn from(widget: &gtk::Widget) -> Self {
        Self(widget.first_child())
    }
}
impl Iterator for ChildIter {
    type Item = gtk::Widget;

    fn next(&mut self) -> Option<Self::Item> {
        let r = self.0.take();
        self.0 = r.as_ref().and_then(|widget| widget.next_sibling());
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdlib::enums::TextEntityType;
    use tdlib::types::{
        FormattedText, TextEntity, TextEntityTypeCustomEmoji, TextEntityTypeMentionName,
        TextEntityTypePreCode, TextEntityTypeTextUrl,
    };

    fn entity(offset: i32, length: i32, r#type: TextEntityType) -> TextEntity {
        TextEntity {
            offset,
            length,
            r#type,
        }
    }

    fn assert_valid_pango(markup: &str) {
        // `gtk::Label` supports `<a href='...'>` on top of Pango markup, whereas
        // `pango::parse_markup` itself only parses core Pango tags. Validate `<a>`
        // syntax & nesting with regex-checked replacement into `<u>`, then run
        // `pango::parse_markup` to verify strict XML & Pango validity.
        let link_re = Regex::new(r"<a href='[^']*'>").unwrap();
        let normalized = link_re.replace_all(markup, "<u>").replace("</a>", "</u>");
        gtk::pango::parse_markup(&normalized, '\0')
            .unwrap_or_else(|e| panic!("Invalid Pango markup `{markup}`: {e}"));
    }

    #[test]
    fn convert_to_markup_handles_single_entities() {
        assert_eq!(
            convert_to_markup("hello".to_string(), &TextEntityType::Spoiler),
            "<span background='#777777' foreground='#777777'>hello</span>"
        );
        assert_eq!(
            convert_to_markup("a\nb".to_string(), &TextEntityType::BlockQuote),
            "<span style='italic' alpha='85%'>▎ a\n▎ b</span>"
        );
        assert_eq!(
            convert_to_markup(
                "fn main() {}".to_string(),
                &TextEntityType::PreCode(TextEntityTypePreCode {
                    language: "rust".to_string(),
                }),
            ),
            "<span size='small' alpha='65%'><tt>rust</tt></span>\n<tt>fn main() {}</tt>"
        );
        assert_eq!(
            convert_to_markup(
                "Alice".to_string(),
                &TextEntityType::MentionName(TextEntityTypeMentionName { user_id: 99 }),
            ),
            "<a href='tg://user?id=99'>Alice</a>"
        );
        assert_eq!(
            convert_to_markup(
                "🔥".to_string(),
                &TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji { custom_emoji_id: 7 }),
            ),
            "🔥"
        );
    }

    #[test]
    fn nested_entities_same_and_inner_offsets() {
        let formatted = FormattedText {
            text: "Hello bold italic world".to_string(),
            entities: vec![
                entity(6, 11, TextEntityType::Bold),
                entity(11, 6, TextEntityType::Italic),
                entity(11, 6, TextEntityType::Underline),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert_eq!(markup, "Hello <b>bold <i><u>italic</u></i></b> world");
    }

    #[test]
    fn overlapping_entities_produce_well_formed_xml() {
        let formatted = FormattedText {
            text: "0123456789".to_string(),
            entities: vec![
                entity(0, 6, TextEntityType::Bold),
                entity(4, 6, TextEntityType::Italic),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert_eq!(markup, "<b>0123<i>45</i></b><i>6789</i>");
    }

    #[test]
    fn utf16_surrogate_pair_emoji_offsets() {
        // "😀" = 2 UTF-16 code units, " " = 1, "bold" = 4 (starts at UTF-16 offset 3), " 🎉 " = 4
        let formatted = FormattedText {
            text: "😀 bold 🎉 end".to_string(),
            entities: vec![
                entity(3, 4, TextEntityType::Bold),
                entity(8, 2, TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji {
                    custom_emoji_id: 123456789,
                })),
                entity(11, 3, TextEntityType::Italic),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert_eq!(markup, "😀 <b>bold</b> 🎉 <i>end</i>");
    }

    #[test]
    fn spoiler_quotes_and_precode_markup() {
        let formatted = FormattedText {
            text: "secret\nline1\nline2\nlet x = 1;".to_string(),
            entities: vec![
                entity(0, 6, TextEntityType::Spoiler),
                entity(7, 11, TextEntityType::BlockQuote),
                entity(
                    19,
                    10,
                    TextEntityType::PreCode(TextEntityTypePreCode {
                        language: "rust".to_string(),
                    }),
                ),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert!(markup.contains("<span background='#777777' foreground='#777777'>secret</span>"));
        assert!(markup.contains("<span style='italic' alpha='85%'>▎ line1\n▎ line2</span>"));
        assert!(markup.contains("<span size='small' alpha='65%'><tt>rust</tt></span>\n<tt>let x = 1;</tt>"));

        let expandable = FormattedText {
            text: "collapsed quote".to_string(),
            entities: vec![entity(0, 15, TextEntityType::ExpandableBlockQuote)],
        };
        let exp_markup = parse_formatted_text(expandable);
        assert_valid_pango(&exp_markup);
        assert_eq!(
            exp_markup,
            "<span style='italic' alpha='85%'>▎ collapsed quote</span>"
        );
    }

    #[test]
    fn mentions_links_commands_and_xml_escaping() {
        let formatted = FormattedText {
            text: "@alice Alice #news /start 4111 <a&b>".to_string(),
            entities: vec![
                entity(0, 6, TextEntityType::Mention),
                entity(
                    7,
                    5,
                    TextEntityType::MentionName(TextEntityTypeMentionName { user_id: 42 }),
                ),
                entity(13, 5, TextEntityType::Hashtag),
                entity(19, 6, TextEntityType::BotCommand),
                entity(26, 4, TextEntityType::BankCardNumber),
                entity(
                    31,
                    5,
                    TextEntityType::TextUrl(TextEntityTypeTextUrl {
                        url: "https://example.com/?q=a&b='1'".to_string(),
                    }),
                ),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert!(markup.contains("<a href='tg://resolve?domain=alice'>@alice</a>"));
        assert!(markup.contains("<a href='tg://user?id=42'>Alice</a>"));
        assert!(markup.contains("<a href='tg://search?query=#news'>#news</a>"));
        assert!(markup.contains("<a href='tg://bot_command?command=/start'>/start</a>"));
        assert!(markup.contains("<a href='tg://bank_card?number=4111'>4111</a>"));
        assert!(markup.contains(
            "<a href='https://example.com/?q=a&amp;b=&apos;1&apos;'>&lt;a&amp;b&gt;</a>"
        ));
    }

    #[test]
    fn url_with_nested_bold_preserves_raw_href_and_escaping() {
        let formatted = FormattedText {
            text: "example.com/?a=1&b=2".to_string(),
            entities: vec![
                entity(0, 20, TextEntityType::Url),
                entity(0, 7, TextEntityType::Bold),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert_eq!(
            markup,
            "<a href='http://example.com/?a=1&amp;b=2'><b>example</b>.com/?a=1&amp;b=2</a>"
        );
    }

    #[test]
    fn invalid_and_out_of_bounds_entities_are_ignored_safely() {
        let formatted = FormattedText {
            text: "hi".to_string(),
            entities: vec![
                entity(-1, 2, TextEntityType::Bold),
                entity(0, 0, TextEntityType::Italic),
                entity(10, 5, TextEntityType::Underline),
            ],
        };

        let markup = parse_formatted_text(formatted);
        assert_valid_pango(&markup);
        assert_eq!(markup, "hi");
    }
}
