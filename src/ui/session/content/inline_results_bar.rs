//! Inline bot (`@bot query`) results panel.
//!
//! [`InlineResultsBar`] sits right above the `ChatActionBar`. The action bar feeds it
//! the raw entry text through [`InlineResultsBar::on_input_text_changed`]; the bar parses
//! `@botusername query`, resolves the bot (cached), debounces
//! `getInlineQueryResults`, and shows the results either as a media grid
//! (photos / GIFs / stickers / videos) or as an article list (everything else),
//! with infinite scroll driven by `next_offset`.
//!
//! The panel never blocks the main thread: thumbnails go through TDLib `downloadFile`
//! and the shared, memory-bounded `texture_cache` (decoded on a worker thread).

// Not mounted by this module itself: the host (`ChatActionBar` / `ChatHistory`) owns the wiring.
#![allow(dead_code)]

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;

use crate::model;
use crate::services::texture_cache;
use crate::utils;

/// Debounce between the last keystroke and the `getInlineQueryResults` request.
const DEBOUNCE_MS: u64 = 280;
/// Maximum height of the results panel (in pixels) before it starts scrolling.
const PANEL_MAX_HEIGHT: i32 = 240;
/// Edge of a square tile in the media grid.
const GRID_TILE_SIZE: i32 = 96;
/// Edge of the square thumbnail in an article row.
const LIST_THUMB_SIZE: i32 = 40;
/// Max decoded texture edge for thumbnails (a bit above tile size for HiDPI).
const THUMB_DECODE_SIZE: u32 = 192;
/// Minimum / maximum length of a bot username (without the `@`).
const MIN_BOT_USERNAME_LEN: usize = 3;
const MAX_BOT_USERNAME_LEN: usize = 32;

// ---------------------------------------------------------------------------------------
// Pure logic (unit tested)
// ---------------------------------------------------------------------------------------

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

    fn icon_name(self) -> &'static str {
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

    fn label(self) -> String {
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
    /// `gtk::FlowBox` of square thumbnails.
    MediaGrid,
    /// `gtk::ListBox` of thumbnail + title + description rows.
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
    generation: u64,
    next_offset: String,
    loading: bool,
    count: usize,
    layout: Option<ResultsLayout>,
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
struct BotInfo {
    user_id: i64,
    placeholder: String,
}

pub(crate) fn bot_supports_inline(bot: &tdlib::types::UserTypeBot) -> bool {
    bot.is_inline || !bot.inline_query_placeholder.is_empty()
}

fn bot_info_from_user(user: &tdlib::types::User) -> Option<BotInfo> {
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
struct ResultInfo {
    kind: ResultKind,
    id: String,
    title: String,
    subtitle: String,
    thumb: Option<tdlib::types::File>,
    minithumbnail: Option<String>,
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

fn describe_result(result: &tdlib::enums::InlineQueryResult) -> ResultInfo {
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

// ---------------------------------------------------------------------------------------
// Widget
// ---------------------------------------------------------------------------------------

/// Action attached to the optional header button of an `InlineQueryResults` page.
#[derive(Clone, Debug, PartialEq, Eq)]
enum HeaderAction {
    StartBot(String),
    WebApp(String),
}

type QueryKey = (String, String);

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct InlineResultsBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) reply_to: Cell<Option<i64>>,

        /// `(client_id, lowercase username) -> bot`; `None` caches "not an inline bot".
        pub(super) bot_cache: RefCell<HashMap<(i32, String), Option<BotInfo>>>,
        pub(super) active_bot: RefCell<Option<BotInfo>>,
        pub(super) active_key: RefCell<Option<QueryKey>>,
        pub(super) paging: RefCell<PagingState>,
        /// `(inline_query_id, result_id)` in display order (matches child indices).
        pub(super) items: RefCell<Vec<(i64, String)>>,
        pub(super) header_action: RefCell<Option<HeaderAction>>,
        pub(super) sending: Cell<bool>,

        pub(super) revealer: gtk::Revealer,
        pub(super) scrolled: gtk::ScrolledWindow,
        pub(super) content: gtk::Box,
        pub(super) header_button: gtk::Button,
        pub(super) flow_box: gtk::FlowBox,
        pub(super) list_box: gtk::ListBox,
        pub(super) status_box: gtk::Box,
        pub(super) spinner: adw::Spinner,
        pub(super) status_label: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InlineResultsBar {
        const NAME: &'static str = "PaplInlineResultsBar";
        type Type = super::InlineResultsBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for InlineResultsBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // An inline result was sent; the action bar should clear its entry/reply.
                    Signal::builder("result-sent").build(),
                    // The header button asked to open the bot chat: `(chat_id)`.
                    Signal::builder("open-bot-chat")
                        .param_types([i64::static_type()])
                        .build(),
                    // The header button asked to open a Web App: `(bot_user_id, url)`.
                    Signal::builder("web-app-requested")
                        .param_types([i64::static_type(), String::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }
    }

    impl WidgetImpl for InlineResultsBar {}
    impl BinImpl for InlineResultsBar {}
}

glib::wrapper! {
    pub(crate) struct InlineResultsBar(ObjectSubclass<imp::InlineResultsBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for InlineResultsBar {
    fn default() -> Self {
        Self::new()
    }
}

impl InlineResultsBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    // ----- public API ---------------------------------------------------------------

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let imp = self.imp();
        if imp.chat.upgrade().as_ref() == chat {
            return;
        }
        imp.chat.set(chat);
        self.dismiss();
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        self.imp().topic.replace(topic_id);
    }

    pub(crate) fn set_reply_to_message_id(&self, reply_to: Option<i64>) {
        self.imp().reply_to.set(reply_to.filter(|id| *id != 0));
    }

    /// Whether the panel is currently shown (lets the host decide if Escape is consumed).
    pub(crate) fn is_revealed(&self) -> bool {
        self.imp().revealer.reveals_child()
    }

    /// Feeds the raw text of the message entry. Cheap when the text is not an inline query.
    pub(crate) fn on_input_text_changed(&self, text: &str) {
        let imp = self.imp();

        let Some((username, query)) = parse_inline_query(text) else {
            self.dismiss();
            return;
        };
        if imp.chat.upgrade().is_none() {
            return;
        }

        let key: QueryKey = (username.to_ascii_lowercase(), query.to_owned());
        if imp.active_key.borrow().as_ref() == Some(&key) {
            return;
        }
        imp.active_key.replace(Some(key.clone()));

        let generation = {
            let mut paging = imp.paging.borrow_mut();
            let generation = paging.reset();
            paging.loading = true;
            generation
        };

        let (username, query) = key;
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                glib::timeout_future(Duration::from_millis(DEBOUNCE_MS)).await;
                if !obj.imp().paging.borrow().is_current(generation) {
                    return;
                }
                obj.run_query(generation, username, query, String::new())
                    .await;
            }
        ));
    }

    /// Hides the panel and cancels every pending request (Escape / chat switch / text cleared).
    pub(crate) fn dismiss(&self) {
        let imp = self.imp();
        // Called on every keystroke of ordinary text: bail out when there is nothing to undo.
        if imp.active_key.borrow().is_none()
            && !imp.revealer.reveals_child()
            && imp.items.borrow().is_empty()
        {
            return;
        }
        imp.active_key.replace(None);
        imp.paging.borrow_mut().reset();
        if imp.revealer.reveals_child() {
            imp.revealer.set_reveal_child(false);
        } else {
            self.clear_results();
        }
    }

    pub(crate) fn connect_result_sent<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("result-sent", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn connect_open_bot_chat<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("open-bot-chat", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let chat_id = values[1].get::<i64>().unwrap();
            f(&obj, chat_id);
            None
        })
    }

    pub(crate) fn connect_web_app_requested<F: Fn(&Self, i64, String) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("web-app-requested", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let bot_user_id = values[1].get::<i64>().unwrap();
            let url = values[2].get::<String>().unwrap();
            f(&obj, bot_user_id, url);
            None
        })
    }

    // ----- UI construction ----------------------------------------------------------

    fn build_ui(&self) {
        let imp = self.imp();

        self.add_css_class("inline-results-bar");

        imp.revealer
            .set_transition_type(gtk::RevealerTransitionType::SlideUp);
        imp.revealer.set_transition_duration(160);
        imp.revealer.set_reveal_child(false);
        imp.revealer
            .connect_child_revealed_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |revealer| {
                    if !revealer.reveals_child() && !revealer.is_child_revealed() {
                        obj.clear_results();
                    }
                }
            ));

        // Header button (`InlineQueryResults.button`).
        imp.header_button.add_css_class("flat");
        imp.header_button.set_margin_start(6);
        imp.header_button.set_margin_end(6);
        imp.header_button.set_margin_top(6);
        imp.header_button.set_visible(false);
        imp.header_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.on_header_button_clicked()
        ));

        // Media grid.
        imp.flow_box.set_selection_mode(gtk::SelectionMode::None);
        imp.flow_box.set_homogeneous(true);
        imp.flow_box.set_valign(gtk::Align::Start);
        imp.flow_box.set_halign(gtk::Align::Fill);
        imp.flow_box.set_min_children_per_line(2);
        imp.flow_box.set_max_children_per_line(12);
        imp.flow_box.set_row_spacing(6);
        imp.flow_box.set_column_spacing(6);
        imp.flow_box.set_margin_start(6);
        imp.flow_box.set_margin_end(6);
        imp.flow_box.set_margin_top(6);
        imp.flow_box.set_margin_bottom(6);
        imp.flow_box.set_activate_on_single_click(true);
        imp.flow_box.set_visible(false);
        imp.flow_box.connect_child_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, child| {
                if let Ok(index) = usize::try_from(child.index()) {
                    obj.activate_item(index);
                }
            }
        ));

        // Article list.
        imp.list_box.set_selection_mode(gtk::SelectionMode::None);
        imp.list_box.set_visible(false);
        imp.list_box.connect_row_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, row| {
                if let Ok(index) = usize::try_from(row.index()) {
                    obj.activate_item(index);
                }
            }
        ));

        // Loading spinner + empty state.
        imp.spinner.set_size_request(28, 28);
        imp.spinner.set_halign(gtk::Align::Center);
        imp.spinner.set_visible(false);
        imp.status_label.add_css_class("dim-label");
        imp.status_label.set_wrap(true);
        imp.status_label.set_justify(gtk::Justification::Center);
        imp.status_label.set_visible(false);
        imp.status_box.set_orientation(gtk::Orientation::Vertical);
        imp.status_box.set_spacing(6);
        imp.status_box.set_margin_top(10);
        imp.status_box.set_margin_bottom(10);
        imp.status_box.set_margin_start(12);
        imp.status_box.set_margin_end(12);
        imp.status_box.append(&imp.spinner);
        imp.status_box.append(&imp.status_label);

        imp.content.set_orientation(gtk::Orientation::Vertical);
        imp.content.append(&imp.header_button);
        imp.content.append(&imp.flow_box);
        imp.content.append(&imp.list_box);
        imp.content.append(&imp.status_box);

        imp.scrolled
            .set_hscrollbar_policy(gtk::PolicyType::Never);
        imp.scrolled.set_propagate_natural_height(true);
        imp.scrolled.set_max_content_height(PANEL_MAX_HEIGHT);
        imp.scrolled.set_child(Some(&imp.content));

        // Infinite scroll: bottom edge, or content that does not fill the viewport.
        imp.scrolled.connect_edge_reached(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, position| {
                if position == gtk::PositionType::Bottom {
                    obj.load_more();
                }
            }
        ));
        imp.scrolled.vadjustment().connect_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |adj| {
                if adj.upper() <= adj.page_size() + 1.0 {
                    obj.load_more();
                }
            }
        ));

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.add_css_class("background");
        outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        outer.append(&imp.scrolled);

        imp.revealer.set_child(Some(&outer));
        self.set_child(Some(&imp.revealer));
    }

    // ----- query flow ---------------------------------------------------------------

    async fn run_query(&self, generation: u64, username: String, query: String, offset: String) {
        let imp = self.imp();
        let first_page = offset.is_empty();

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();

        let bot = self.resolve_bot(client_id, &username).await;
        if !imp.paging.borrow().is_current(generation) {
            return;
        }
        let Some(bot) = bot else {
            // Not an inline bot (e.g. a plain `@mention`): stay silent and hidden.
            imp.paging.borrow_mut().fail(generation);
            imp.revealer.set_reveal_child(false);
            return;
        };

        let previous = imp.active_bot.replace(Some(bot.clone()));
        if previous.as_ref() != Some(&bot) {
            self.clear_results();
        }
        imp.paging.borrow_mut().loading = true;
        imp.revealer.set_reveal_child(true);
        self.update_status();

        let result = tdlib::functions::get_inline_query_results(
            bot.user_id,
            chat_id,
            None,
            query,
            offset,
            client_id,
        )
        .await;

        if !imp.paging.borrow().is_current(generation) {
            return;
        }

        match result {
            Ok(tdlib::enums::InlineQueryResults::InlineQueryResults(results)) => {
                self.apply_page(generation, results, first_page);
            }
            Err(e) => {
                log::debug!("Inline query failed: {e:?}");
                imp.paging.borrow_mut().fail(generation);
                if first_page {
                    self.clear_results();
                }
                self.update_status();
            }
        }
    }

    async fn resolve_bot(&self, client_id: i32, username: &str) -> Option<BotInfo> {
        let key = (client_id, username.to_ascii_lowercase());
        if let Some(cached) = self.imp().bot_cache.borrow().get(&key) {
            return cached.clone();
        }

        let td_chat = match tdlib::functions::search_public_chat(username.to_owned(), client_id)
            .await
        {
            Ok(tdlib::enums::Chat::Chat(chat)) => chat,
            Err(e) => {
                // 400 = definitely no such public chat; anything else may be transient.
                if e.code == 400 {
                    self.imp().bot_cache.borrow_mut().insert(key, None);
                }
                return None;
            }
        };

        let tdlib::enums::ChatType::Private(private) = td_chat.r#type else {
            self.imp().bot_cache.borrow_mut().insert(key, None);
            return None;
        };

        let user = match tdlib::functions::get_user(private.user_id, client_id).await {
            Ok(tdlib::enums::User::User(user)) => user,
            Err(e) => {
                log::debug!("Could not load inline bot user: {e:?}");
                return None;
            }
        };

        let info = bot_info_from_user(&user);
        self.imp().bot_cache.borrow_mut().insert(key, info.clone());
        info
    }

    fn load_more(&self) {
        let imp = self.imp();

        let Some((query_username, query)) = imp.active_key.borrow().clone() else {
            return;
        };
        let (generation, offset) = {
            let mut paging = imp.paging.borrow_mut();
            if !paging.can_load_more() {
                return;
            }
            paging.loading = true;
            (paging.generation, paging.next_offset.clone())
        };

        self.update_status();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.run_query(generation, query_username, query, offset)
                    .await;
            }
        ));
    }

    fn apply_page(
        &self,
        generation: u64,
        results: tdlib::types::InlineQueryResults,
        first_page: bool,
    ) {
        let imp = self.imp();

        if first_page {
            self.clear_results();
            self.apply_header_button(results.button.as_ref());
        }

        let infos: Vec<ResultInfo> = results.results.iter().map(describe_result).collect();
        let layout = imp
            .paging
            .borrow()
            .layout
            .or_else(|| layout_for_kinds(infos.iter().map(|info| info.kind)));

        if let Some(layout) = layout {
            imp.flow_box
                .set_visible(layout == ResultsLayout::MediaGrid);
            imp.list_box
                .set_visible(layout == ResultsLayout::ArticleList);

            let session = imp.chat.upgrade().map(|chat| chat.session_());
            for info in &infos {
                imp.items
                    .borrow_mut()
                    .push((results.inline_query_id, info.id.clone()));
                match layout {
                    ResultsLayout::MediaGrid => {
                        imp.flow_box.append(&build_grid_tile(info, session.as_ref()));
                    }
                    ResultsLayout::ArticleList => {
                        imp.list_box.append(&build_list_row(info, session.as_ref()));
                    }
                }
            }
        }

        imp.paging.borrow_mut().finish_page(
            generation,
            results.next_offset,
            infos.len(),
            layout,
        );
        self.update_status();
    }

    fn apply_header_button(&self, button: Option<&tdlib::types::InlineQueryResultsButton>) {
        let imp = self.imp();
        match button {
            Some(button) => {
                let action = match &button.r#type {
                    tdlib::enums::InlineQueryResultsButtonType::StartBot(start) => {
                        HeaderAction::StartBot(start.parameter.clone())
                    }
                    tdlib::enums::InlineQueryResultsButtonType::WebApp(web_app) => {
                        HeaderAction::WebApp(web_app.url.clone())
                    }
                };
                imp.header_button.set_label(&button.text);
                imp.header_button.set_visible(true);
                imp.header_action.replace(Some(action));
            }
            None => {
                imp.header_button.set_visible(false);
                imp.header_action.replace(None);
            }
        }
    }

    fn on_header_button_clicked(&self) {
        let imp = self.imp();
        let Some(action) = imp.header_action.borrow().clone() else {
            return;
        };
        let Some(bot) = imp.active_bot.borrow().clone() else {
            return;
        };

        match action {
            HeaderAction::WebApp(url) => {
                self.emit_by_name::<()>("web-app-requested", &[&bot.user_id, &url]);
                self.dismiss();
            }
            HeaderAction::StartBot(parameter) => {
                let Some(chat) = imp.chat.upgrade() else {
                    return;
                };
                let client_id = chat.session_().client_().id();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let bot_chat =
                            match tdlib::functions::create_private_chat(bot.user_id, false, client_id)
                                .await
                            {
                                Ok(tdlib::enums::Chat::Chat(chat)) => chat,
                                Err(e) => {
                                    log::warn!("Could not open bot chat: {e:?}");
                                    utils::show_toast(&obj, gettext("Could not open the bot chat"));
                                    return;
                                }
                            };

                        if let Err(e) = tdlib::functions::send_bot_start_message(
                            bot.user_id,
                            bot_chat.id,
                            parameter,
                            client_id,
                        )
                        .await
                        {
                            log::warn!("Could not start bot: {e:?}");
                            utils::show_toast(&obj, gettext("Could not start the bot"));
                            return;
                        }

                        obj.emit_by_name::<()>("open-bot-chat", &[&bot_chat.id]);
                        obj.dismiss();
                    }
                ));
            }
        }
    }

    fn activate_item(&self, index: usize) {
        let imp = self.imp();
        if imp.sending.get() {
            return;
        }
        let Some((query_id, result_id)) = imp.items.borrow().get(index).cloned() else {
            return;
        };
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let topic = imp.topic.borrow().clone();
        let reply_to = imp.reply_to.get().map(|message_id| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
            })
        });

        imp.sending.set(true);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::send_inline_query_result_message(
                    chat_id, topic, reply_to, None, query_id, result_id, false, client_id,
                )
                .await;
                obj.imp().sending.set(false);

                match result {
                    Ok(_) => {
                        obj.emit_by_name::<()>("result-sent", &[]);
                        obj.dismiss();
                    }
                    Err(e) => {
                        log::warn!("Could not send inline result: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }

    // ----- display helpers ----------------------------------------------------------

    fn clear_results(&self) {
        let imp = self.imp();
        imp.items.borrow_mut().clear();
        imp.flow_box.remove_all();
        imp.list_box.remove_all();
        imp.flow_box.set_visible(false);
        imp.list_box.set_visible(false);
        imp.header_button.set_visible(false);
        imp.header_action.replace(None);
        imp.content.set_opacity(1.0);
        self.update_status();
    }

    fn update_status(&self) {
        let imp = self.imp();
        let (loading, count) = {
            let paging = imp.paging.borrow();
            (paging.loading, paging.count)
        };
        let shown = imp.items.borrow().len();
        let has_button = imp.header_button.is_visible();

        imp.spinner.set_visible(loading);
        // Old results stay on screen (dimmed) while the first page of a new query loads.
        imp.content
            .set_opacity(if loading && count == 0 && shown > 0 { 0.5 } else { 1.0 });

        let show_empty = !loading && shown == 0 && !has_button && self.is_revealed();
        if show_empty {
            let placeholder = imp
                .active_bot
                .borrow()
                .as_ref()
                .map(|bot| bot.placeholder.clone())
                .unwrap_or_default();
            let query_is_empty = imp
                .active_key
                .borrow()
                .as_ref()
                .is_some_and(|(_, query)| query.trim().is_empty());
            imp.status_label
                .set_label(&if query_is_empty && !placeholder.is_empty() {
                    placeholder
                } else {
                    gettext("No results")
                });
        }
        imp.status_label.set_visible(show_empty);
    }
}

// ---------------------------------------------------------------------------------------
// Row / tile builders
// ---------------------------------------------------------------------------------------

/// A square slot showing a placeholder (minithumbnail or icon) that is replaced by the real
/// thumbnail once it has been downloaded and decoded off the main thread.
fn build_thumb_slot(
    info: &ResultInfo,
    session: Option<&model::ClientStateSession>,
    size: i32,
    fit: gtk::ContentFit,
) -> adw::Bin {
    let slot = adw::Bin::builder()
        .width_request(size)
        .height_request(size)
        .overflow(gtk::Overflow::Hidden)
        .build();

    if let Some(texture) = info
        .minithumbnail
        .as_deref()
        .and_then(texture_cache::get_or_decode_minithumbnail)
    {
        slot.set_child(Some(&make_picture(&texture, size, fit)));
    } else {
        let icon = gtk::Image::builder()
            .icon_name(info.kind.icon_name())
            .pixel_size((size / 3).max(16))
            .css_classes(["dim-label"])
            .build();
        slot.set_child(Some(&icon));
    }

    if let (Some(file), Some(session)) = (info.thumb.clone(), session) {
        load_thumbnail(&slot, session, file, size, fit);
    }
    slot
}

fn make_picture(texture: &gtk::gdk::Texture, size: i32, fit: gtk::ContentFit) -> gtk::Picture {
    let picture = gtk::Picture::new();
    picture.set_paintable(Some(texture));
    picture.set_content_fit(fit);
    picture.set_can_shrink(true);
    picture.set_size_request(size, size);
    picture
}

fn load_thumbnail(
    slot: &adw::Bin,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
    size: i32,
    fit: gtk::ContentFit,
) {
    let file_id = file.id;
    if let Some(cached) = texture_cache::get_cached_file(file_id, THUMB_DECODE_SIZE) {
        slot.set_child(Some(&make_picture(&cached, size, fit)));
        return;
    }

    utils::spawn(clone!(
        #[weak]
        slot,
        #[weak]
        session,
        async move {
            let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
                file.local.path
            } else {
                match session.download_file(file_id).await {
                    Ok(downloaded) if !downloaded.local.path.is_empty() => downloaded.local.path,
                    Ok(_) => return,
                    Err(e) => {
                        log::debug!("Inline result thumbnail download failed (file_id={file_id}): {e:?}");
                        return;
                    }
                }
            };

            if let Some(texture) =
                texture_cache::load_file_texture(file_id, path, THUMB_DECODE_SIZE).await
            {
                slot.set_child(Some(&make_picture(&texture, size, fit)));
            }
        }
    ));
}

fn build_grid_tile(info: &ResultInfo, session: Option<&model::ClientStateSession>) -> gtk::Widget {
    let fit = if info.kind == ResultKind::Sticker {
        gtk::ContentFit::Contain
    } else {
        gtk::ContentFit::Cover
    };
    let tile = build_thumb_slot(info, session, GRID_TILE_SIZE, fit);
    if info.kind != ResultKind::Sticker {
        tile.add_css_class("card");
    }
    tile.set_tooltip_text(Some(&info.title));
    tile.upcast()
}

fn build_list_row(info: &ResultInfo, session: Option<&model::ClientStateSession>) -> gtk::Widget {
    let row = adw::ActionRow::builder()
        .title(info.title.as_str())
        .subtitle(info.subtitle.as_str())
        .title_lines(1)
        .subtitle_lines(2)
        .use_markup(false)
        .activatable(true)
        .build();

    let thumb = build_thumb_slot(info, session, LIST_THUMB_SIZE, gtk::ContentFit::Cover);
    thumb.set_valign(gtk::Align::Center);
    thumb.add_css_class("card");
    row.add_prefix(&thumb);
    row.upcast()
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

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
