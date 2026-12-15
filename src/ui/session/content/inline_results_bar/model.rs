use gettextrs::gettext;

/// Minimum / maximum length of a bot username (without the `@`).
const MIN_BOT_USERNAME_LEN: usize = 3;
const MAX_BOT_USERNAME_LEN: usize = 32;

/// Parses `@botusername <query>` at the very start of the input.
///
/// Returns `(username_without_at, query)`. The username must be followed by a whitespace
/// character (so `@user` while still typing does not fire); everything after that single
/// separator is the query, which may be empty (`"@gif "`) or multiline.
pub(crate) fn parse_inline_query(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('@')?;
    // The username ends at the first non `[A-Za-z0-9_]` character; if there is none, the
    // user is still typing the username.
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let (username, tail) = rest.split_at(end);

    if username.len() < MIN_BOT_USERNAME_LEN || username.len() > MAX_BOT_USERNAME_LEN {
        return None;
    }
    if !username.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }

    let mut tail_chars = tail.chars();
    let separator = tail_chars.next()?;
    if !separator.is_whitespace() {
        return None;
    }

    Some((username, tail_chars.as_str()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultKind {
    Article,
    Contact,
    Location,
    Venue,
    Game,
    Animation,
    Audio,
    Document,
    Photo,
    Sticker,
    Video,
    VoiceNote,
}

impl ResultKind {
    pub(crate) fn of(result: &tdlib::enums::InlineQueryResult) -> Self {
        use tdlib::enums::InlineQueryResult as R;
        match result {
            R::Article(_) => Self::Article,
            R::Contact(_) => Self::Contact,
            R::Location(_) => Self::Location,
            R::Venue(_) => Self::Venue,
            R::Game(_) => Self::Game,
            R::Animation(_) => Self::Animation,
            R::Audio(_) => Self::Audio,
            R::Document(_) => Self::Document,
            R::Photo(_) => Self::Photo,
            R::Sticker(_) => Self::Sticker,
            R::Video(_) => Self::Video,
            R::VoiceNote(_) => Self::VoiceNote,
        }
    }

    /// Media results are shown as a thumbnail grid.
    pub(crate) fn is_media(self) -> bool {
        matches!(
            self,
            Self::Photo | Self::Animation | Self::Sticker | Self::Video
        )
    }

    pub(crate) fn icon_name(self) -> &'static str {
        match self {
            Self::Article | Self::Document => "text-x-generic-symbolic",
            Self::Contact => "avatar-default-symbolic",
            Self::Location | Self::Venue => "mark-location-symbolic",
            Self::Game => "applications-games-symbolic",
            Self::Animation | Self::Video => "video-x-generic-symbolic",
            Self::Audio => "audio-x-generic-symbolic",
            Self::Photo | Self::Sticker => "image-x-generic-symbolic",
            Self::VoiceNote => "audio-input-microphone-symbolic",
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Article => gettext("Article"),
            Self::Contact => gettext("Contact"),
            Self::Location => gettext("Location"),
            Self::Venue => gettext("Venue"),
            Self::Game => gettext("Game"),
            Self::Animation => gettext("GIF"),
            Self::Audio => gettext("Audio"),
            Self::Document => gettext("Document"),
            Self::Photo => gettext("Photo"),
            Self::Sticker => gettext("Sticker"),
            Self::Video => gettext("Video"),
            Self::VoiceNote => gettext("Voice message"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultsLayout {
    /// Virtualized `gtk::GridView` of square thumbnails.
    MediaGrid,
    /// Virtualized `gtk::ListView` of thumbnail + title + description rows.
    ArticleList,
}

/// Picks the layout for a page of results; `None` for an empty page.
///
/// Like Unigram's `InlineBotResultsView`, the grid is used only when every result is a
/// media result; any article-like result forces the list.
pub(crate) fn layout_for_kinds(
    kinds: impl IntoIterator<Item = ResultKind>,
) -> Option<ResultsLayout> {
    let mut any = false;
    for kind in kinds {
        any = true;
        if !kind.is_media() {
            return Some(ResultsLayout::ArticleList);
        }
    }
    any.then_some(ResultsLayout::MediaGrid)
}

/// Pagination / staleness state of the current query.
#[derive(Debug, Default)]
pub(crate) struct PagingState {
    pub(super) generation: u64,
    pub(super) next_offset: String,
    pub(super) loading: bool,
    pub(super) count: usize,
    pub(super) layout: Option<ResultsLayout>,
}

impl PagingState {
    /// Starts a brand new query: invalidates every in-flight request and clears pagination.
    /// Returns the new generation.
    pub(crate) fn reset(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.next_offset.clear();
        self.loading = false;
        self.count = 0;
        self.layout = None;
        self.generation
    }

    pub(crate) fn current_generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }

    pub(crate) fn can_load_more(&self) -> bool {
        !self.loading && !self.next_offset.is_empty()
    }

    /// Records a delivered page. Returns `false` (and changes nothing) for a stale page.
    pub(crate) fn finish_page(
        &mut self,
        generation: u64,
        next_offset: String,
        added: usize,
        layout: Option<ResultsLayout>,
    ) -> bool {
        if !self.is_current(generation) {
            return false;
        }
        self.loading = false;
        self.count += added;
        // A page without results ends pagination even if the bot keeps sending an offset,
        // otherwise "fill the viewport" could spin forever.
        self.next_offset = if added == 0 { String::new() } else { next_offset };
        if self.layout.is_none() {
            self.layout = layout;
        }
        true
    }

    /// Records a failed request: stop paginating this query.
    pub(crate) fn fail(&mut self, generation: u64) -> bool {
        if !self.is_current(generation) {
            return false;
        }
        self.loading = false;
        self.next_offset.clear();
        true
    }
}

/// A bot that can answer inline queries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BotInfo {
    pub(super) user_id: i64,
    pub(super) placeholder: String,
}

pub(crate) fn bot_supports_inline(bot: &tdlib::types::UserTypeBot) -> bool {
    bot.is_inline || !bot.inline_query_placeholder.is_empty()
}

pub(super) fn bot_info_from_user(user: &tdlib::types::User) -> Option<BotInfo> {
    match &user.r#type {
        tdlib::enums::UserType::Bot(bot) if bot_supports_inline(bot) => Some(BotInfo {
            user_id: user.id,
            placeholder: bot.inline_query_placeholder.clone(),
        }),
        _ => None,
    }
}

/// Display data extracted from one `InlineQueryResult`.
#[derive(Clone, Debug)]
pub(crate) struct ResultInfo {
    pub(crate) kind: ResultKind,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) thumb: Option<tdlib::types::File>,
    pub(crate) minithumbnail: Option<String>,
}

fn first_non_empty(candidates: &[&str]) -> String {
    candidates
        .iter()
        .find(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn format_duration(secs: i32) -> String {
    let secs = secs.max(0);
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Only static raster thumbnails can be decoded by the image loader.
fn static_thumb_file(thumbnail: Option<&tdlib::types::Thumbnail>) -> Option<tdlib::types::File> {
    use tdlib::enums::ThumbnailFormat as F;
    let thumbnail = thumbnail?;
    matches!(thumbnail.format, F::Jpeg | F::Png | F::Webp).then(|| thumbnail.file.clone())
}

/// Smallest photo size with an edge of at least 180px, else the biggest available.
fn photo_thumb_file(photo: &tdlib::types::Photo) -> Option<tdlib::types::File> {
    photo
        .sizes
        .iter()
        .find(|s| s.width.max(s.height) >= 180)
        .or_else(|| photo.sizes.last())
        .map(|s| s.photo.clone())
}

fn mini(m: &Option<tdlib::types::Minithumbnail>) -> Option<String> {
    m.as_ref().map(|m| m.data.clone())
}

pub(crate) fn describe_result(result: &tdlib::enums::InlineQueryResult) -> ResultInfo {
    use tdlib::enums::InlineQueryResult as R;

    let kind = ResultKind::of(result);
    let mut info = ResultInfo {
        kind,
        id: String::new(),
        title: String::new(),
        subtitle: String::new(),
        thumb: None,
        minithumbnail: None,
    };

    match result {
        R::Article(a) => {
            info.id = a.id.clone();
            info.title = first_non_empty(&[&a.title, &a.url]);
            info.subtitle = a.description.trim().to_owned();
            info.thumb = static_thumb_file(a.thumbnail.as_ref());
        }
        R::Contact(c) => {
            info.id = c.id.clone();
            info.title = first_non_empty(&[&format!(
                "{} {}",
                c.contact.first_name, c.contact.last_name
            )]);
            info.subtitle = c.contact.phone_number.clone();
            info.thumb = static_thumb_file(c.thumbnail.as_ref());
        }
        R::Location(l) => {
            info.id = l.id.clone();
            info.title = first_non_empty(&[&l.title]);
            info.subtitle = format!("{:.5}, {:.5}", l.location.latitude, l.location.longitude);
            info.thumb = static_thumb_file(l.thumbnail.as_ref());
        }
        R::Venue(v) => {
            info.id = v.id.clone();
            info.title = first_non_empty(&[&v.venue.title]);
            info.subtitle = v.venue.address.trim().to_owned();
            info.thumb = static_thumb_file(v.thumbnail.as_ref());
        }
        R::Game(g) => {
            info.id = g.id.clone();
            info.title = first_non_empty(&[&g.game.title, &g.game.short_name]);
            info.subtitle = g.game.description.trim().to_owned();
            info.thumb = photo_thumb_file(&g.game.photo);
            info.minithumbnail = mini(&g.game.photo.minithumbnail);
        }
        R::Animation(a) => {
            info.id = a.id.clone();
            info.title = first_non_empty(&[&a.title, &a.animation.file_name]);
            info.thumb = static_thumb_file(a.animation.thumbnail.as_ref());
            info.minithumbnail = mini(&a.animation.minithumbnail);
        }
        R::Audio(a) => {
            info.id = a.id.clone();
            info.title = first_non_empty(&[&a.audio.title, &a.audio.file_name]);
            let duration = format_duration(a.audio.duration);
            info.subtitle = if a.audio.performer.trim().is_empty() {
                duration
            } else {
                format!("{} · {}", a.audio.performer.trim(), duration)
            };
            info.thumb = static_thumb_file(a.audio.album_cover_thumbnail.as_ref());
            info.minithumbnail = mini(&a.audio.album_cover_minithumbnail);
        }
        R::Document(d) => {
            info.id = d.id.clone();
            info.title = first_non_empty(&[&d.title, &d.document.file_name]);
            info.subtitle = first_non_empty(&[&d.description, &d.document.mime_type]);
            info.thumb = static_thumb_file(d.document.thumbnail.as_ref());
            info.minithumbnail = mini(&d.document.minithumbnail);
        }
        R::Photo(p) => {
            info.id = p.id.clone();
            info.title = first_non_empty(&[&p.title]);
            info.subtitle = p.description.trim().to_owned();
            info.thumb = photo_thumb_file(&p.photo);
            info.minithumbnail = mini(&p.photo.minithumbnail);
        }
        R::Sticker(s) => {
            info.id = s.id.clone();
            info.title = first_non_empty(&[&s.sticker.emoji]);
            info.thumb = static_thumb_file(s.sticker.thumbnail.as_ref()).or_else(|| {
                matches!(s.sticker.format, tdlib::enums::StickerFormat::Webp)
                    .then(|| s.sticker.sticker.clone())
            });
        }
        R::Video(v) => {
            info.id = v.id.clone();
            info.title = first_non_empty(&[&v.title, &v.video.file_name]);
            info.subtitle = first_non_empty(&[&v.description]);
            info.thumb = static_thumb_file(v.video.thumbnail.as_ref());
            info.minithumbnail = mini(&v.video.minithumbnail);
        }
        R::VoiceNote(v) => {
            info.id = v.id.clone();
            info.title = first_non_empty(&[&v.title]);
            info.subtitle = format_duration(v.voice_note.duration);
        }
    }

    if info.title.is_empty() {
        info.title = kind.label();
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_username_and_query() {
        assert_eq!(parse_inline_query("@gif cat"), Some(("gif", "cat")));
        assert_eq!(
            parse_inline_query("@Some_Bot hello world"),
            Some(("Some_Bot", "hello world"))
        );
    }

    #[test]
    fn parses_empty_query_after_space() {
        assert_eq!(parse_inline_query("@vid "), Some(("vid", "")));
        assert_eq!(parse_inline_query("@gif "), Some(("gif", "")));
    }

    #[test]
    fn rejects_username_without_trailing_whitespace() {
        assert_eq!(parse_inline_query("@user"), None);
        assert_eq!(parse_inline_query("@gif"), None);
        assert_eq!(parse_inline_query("@gif!"), None);
        assert_eq!(parse_inline_query("@"), None);
    }

    #[test]
    fn rejects_query_not_at_start() {
        assert_eq!(parse_inline_query("hello @gif cat"), None);
        assert_eq!(parse_inline_query(" @gif cat"), None);
        assert_eq!(parse_inline_query("  @gif cat"), None);
        assert_eq!(parse_inline_query(""), None);
    }

    #[test]
    fn rejects_too_short_or_too_long_username() {
        assert_eq!(parse_inline_query("@a cat"), None);
        assert_eq!(parse_inline_query("@ab cat"), None);
        let long = format!("@{} q", "a".repeat(MAX_BOT_USERNAME_LEN + 1));
        assert_eq!(parse_inline_query(&long), None);
        let max = format!("@{} q", "a".repeat(MAX_BOT_USERNAME_LEN));
        assert!(parse_inline_query(&max).is_some());
    }

    #[test]
    fn rejects_username_starting_with_digit_or_underscore() {
        assert_eq!(parse_inline_query("@1bot cat"), None);
        assert_eq!(parse_inline_query("@_bot cat"), None);
    }

    #[test]
    fn keeps_multiline_and_extra_whitespace_in_query() {
        assert_eq!(parse_inline_query("@gif cat\ndog"), Some(("gif", "cat\ndog")));
        assert_eq!(parse_inline_query("@gif\ncat"), Some(("gif", "cat")));
        assert_eq!(parse_inline_query("@gif  cat"), Some(("gif", " cat")));
        assert_eq!(parse_inline_query("@gif cat "), Some(("gif", "cat ")));
    }

    #[test]
    fn layout_is_grid_only_for_all_media() {
        use ResultKind::*;
        assert_eq!(
            layout_for_kinds([Photo, Animation, Sticker, Video]),
            Some(ResultsLayout::MediaGrid)
        );
        assert_eq!(layout_for_kinds([Photo]), Some(ResultsLayout::MediaGrid));
    }

    #[test]
    fn layout_is_list_for_article_like_or_mixed() {
        use ResultKind::*;
        for kind in [Article, Contact, Location, Venue, Audio, Document, VoiceNote, Game] {
            assert_eq!(layout_for_kinds([kind]), Some(ResultsLayout::ArticleList));
        }
        assert_eq!(
            layout_for_kinds([Photo, Article, Photo]),
            Some(ResultsLayout::ArticleList)
        );
    }

    #[test]
    fn layout_of_empty_page_is_none() {
        assert_eq!(layout_for_kinds(std::iter::empty()), None);
    }

    #[test]
    fn paging_reset_clears_state_and_invalidates_old_requests() {
        let mut paging = PagingState::default();
        let first = paging.reset();
        paging.loading = true;
        assert!(paging.finish_page(first, "next".into(), 5, Some(ResultsLayout::MediaGrid)));
        assert_eq!(paging.count, 5);
        assert_eq!(paging.next_offset, "next");
        assert_eq!(paging.layout, Some(ResultsLayout::MediaGrid));
        assert!(paging.can_load_more());

        let second = paging.reset();
        assert_ne!(first, second);
        assert_eq!(paging.count, 0);
        assert!(paging.next_offset.is_empty());
        assert_eq!(paging.layout, None);
        assert!(!paging.loading);
        assert!(!paging.can_load_more());
        // A late page of the previous query is dropped.
        assert!(!paging.finish_page(first, "stale".into(), 3, Some(ResultsLayout::ArticleList)));
        assert_eq!(paging.count, 0);
        assert!(paging.next_offset.is_empty());
        assert!(!paging.fail(first));
    }

    #[test]
    fn paging_does_not_load_more_while_loading_or_without_offset() {
        let mut paging = PagingState::default();
        let gen = paging.reset();
        paging.loading = true;
        assert!(!paging.can_load_more());
        paging.finish_page(gen, "o1".into(), 2, Some(ResultsLayout::ArticleList));
        assert!(paging.can_load_more());
        paging.loading = true;
        assert!(!paging.can_load_more());
        paging.finish_page(gen, String::new(), 2, None);
        assert_eq!(paging.count, 4);
        assert!(!paging.can_load_more());
    }

    #[test]
    fn empty_page_stops_pagination() {
        let mut paging = PagingState::default();
        let gen = paging.reset();
        paging.finish_page(gen, "still-more".into(), 0, None);
        assert!(!paging.can_load_more());
    }

    #[test]
    fn failure_stops_pagination_but_keeps_generation() {
        let mut paging = PagingState::default();
        let gen = paging.reset();
        paging.finish_page(gen, "o".into(), 1, Some(ResultsLayout::ArticleList));
        paging.loading = true;
        assert!(paging.fail(gen));
        assert!(paging.is_current(gen));
        assert!(!paging.can_load_more());
    }

    #[test]
    fn first_page_layout_sticks_for_later_pages() {
        let mut paging = PagingState::default();
        let gen = paging.reset();
        paging.finish_page(gen, "o".into(), 1, Some(ResultsLayout::MediaGrid));
        paging.finish_page(gen, "p".into(), 1, Some(ResultsLayout::ArticleList));
        assert_eq!(paging.layout, Some(ResultsLayout::MediaGrid));
    }

    #[test]
    fn bot_inline_support_detection() {
        let mut bot = tdlib::types::UserTypeBot::default();
        assert!(!bot_supports_inline(&bot));
        bot.is_inline = true;
        assert!(bot_supports_inline(&bot));
        bot.is_inline = false;
        bot.inline_query_placeholder = "Search GIFs".into();
        assert!(bot_supports_inline(&bot));
    }

    #[test]
    fn describes_article_result() {
        let result = tdlib::enums::InlineQueryResult::Article(tdlib::types::InlineQueryResultArticle {
            id: "a1".into(),
            url: "https://example.org".into(),
            title: "  ".into(),
            description: " Some text ".into(),
            thumbnail: None,
        });
        let info = describe_result(&result);
        assert_eq!(info.kind, ResultKind::Article);
        assert_eq!(info.id, "a1");
        // Empty title falls back to the URL.
        assert_eq!(info.title, "https://example.org");
        assert_eq!(info.subtitle, "Some text");
        assert!(info.thumb.is_none());
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(-3), "0:00");
    }
}
