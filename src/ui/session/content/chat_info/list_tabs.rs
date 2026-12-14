use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::helpers::extract_links_from_message;
use super::helpers::format_duration;
use super::helpers::format_file_size;
use super::helpers::format_message_date;
use super::helpers::open_external_uri;
use super::helpers::open_local_file;
use super::media_tab::build_empty_state;
use super::ChatInfoWindow;
use crate::model;
use crate::strings;
use crate::utils;

const LIST_PAGE_SIZE: i32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SharedListKind {
    Files,
    Links,
    Audio,
    Voice,
}

impl SharedListKind {
    fn td_filter(self) -> tdlib::enums::SearchMessagesFilter {
        match self {
            Self::Files => tdlib::enums::SearchMessagesFilter::Document,
            Self::Links => tdlib::enums::SearchMessagesFilter::Url,
            Self::Audio => tdlib::enums::SearchMessagesFilter::Audio,
            Self::Voice => tdlib::enums::SearchMessagesFilter::VoiceNote,
        }
    }

    fn empty_state(self) -> (&'static str, String, String) {
        match self {
            Self::Files => (
                "folder-documents-symbolic",
                gettext("No Shared Files"),
                gettext("Documents and files shared in this chat will appear here."),
            ),
            Self::Links => (
                "insert-link-symbolic",
                gettext("No Shared Links"),
                gettext("Links shared in this chat will appear here."),
            ),
            Self::Audio => (
                "audio-x-generic-symbolic",
                gettext("No Shared Audio"),
                gettext("Music and audio files shared in this chat will appear here."),
            ),
            Self::Voice => (
                "audio-input-microphone-symbolic",
                gettext("No Voice Messages"),
                gettext("Voice messages shared in this chat will appear here."),
            ),
        }
    }
}

#[derive(Debug, Default)]
struct ListTabState {
    loaded_initial: bool,
    is_loading: bool,
    next_from_message_id: i64,
    has_more: bool,
    seen_ids: HashSet<i64>,
    row_count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct SharedListTab {
    kind: SharedListKind,
    root: gtk::Box,
    list_box: gtk::ListBox,
    spinner: gtk::Spinner,
    empty_box: gtk::Box,
    load_more_btn: gtk::Button,
    state: Rc<RefCell<ListTabState>>,
}

impl SharedListTab {
    pub(crate) fn new(
        kind: SharedListKind,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(8)
            .margin_bottom(16)
            .build();

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .visible(false)
            .build();

        let spinner = gtk::Spinner::builder()
            .halign(gtk::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .visible(false)
            .build();

        let (icon, title, subtitle) = kind.empty_state();
        let empty_box = build_empty_state(icon, &title, &subtitle);
        empty_box.set_visible(false);

        let load_more_btn = gtk::Button::builder()
            .label(gettext("Load More"))
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .visible(false)
            .build();

        root.append(&list_box);
        root.append(&spinner);
        root.append(&empty_box);
        root.append(&load_more_btn);

        let tab = Self {
            kind,
            root,
            list_box,
            spinner,
            empty_box,
            load_more_btn: load_more_btn.clone(),
            state: Rc::new(RefCell::new(ListTabState::default())),
        };

        let tab_clone = tab.clone();
        let gen_clone = generation.clone();
        load_more_btn.connect_clicked(clone!(
            #[weak]
            window,
            #[weak]
            chat,
            move |_| {
                tab_clone.load_next_page(&window, &chat, &gen_clone);
            }
        ));

        tab
    }

    pub(crate) fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub(crate) fn ensure_loaded(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) {
        let should_load = {
            let mut state = self.state.borrow_mut();
            if state.loaded_initial {
                false
            } else {
                state.loaded_initial = true;
                state.has_more = true;
                true
            }
        };

        if should_load {
            self.load_next_page(window, chat, generation);
        }
    }

    fn load_next_page(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) {
        let from_message_id = {
            let mut state = self.state.borrow_mut();
            if state.is_loading || !state.has_more {
                return;
            }
            state.is_loading = true;
            state.next_from_message_id
        };

        let expected_gen = generation.get();
        let chat_id = chat.id();
        let session = chat.session_();
        let client_id = session.client_().id();
        let filter = self.kind.td_filter();

        self.spinner.set_visible(true);
        self.spinner.start();
        self.load_more_btn.set_sensitive(false);

        let tab = self.clone();
        let gen_rc = generation.clone();

        utils::spawn(clone!(
            #[weak]
            window,
            #[weak]
            session,
            async move {
                let res = tdlib::functions::search_chat_messages(
                    chat_id,
                    None,
                    String::new(),
                    None,
                    from_message_id,
                    0,
                    LIST_PAGE_SIZE,
                    Some(filter),
                    client_id,
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                tab.spinner.stop();
                tab.spinner.set_visible(false);
                tab.load_more_btn.set_sensitive(true);

                match res {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                        let next_id = found.next_from_message_id;
                        let mut added_rows = 0usize;

                        for td_msg in found.messages {
                            let is_new = tab.state.borrow_mut().seen_ids.insert(td_msg.id);
                            if !is_new {
                                continue;
                            }

                            let rows = build_rows_for_message(
                                tab.kind,
                                &window,
                                &session,
                                &td_msg,
                                &gen_rc,
                                expected_gen,
                            );
                            for row in rows {
                                tab.list_box.append(&row);
                                added_rows += 1;
                            }
                        }

                        let (has_more, is_empty) = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.next_from_message_id = next_id;
                            state.row_count += added_rows;
                            state.has_more = next_id != 0 && added_rows > 0;
                            (state.has_more, state.row_count == 0)
                        };

                        tab.list_box.set_visible(!is_empty);
                        tab.load_more_btn.set_visible(has_more);
                        tab.empty_box.set_visible(is_empty);
                    }
                    Err(err) => {
                        log::warn!("Failed to load {:?} tab: {err:?}", tab.kind);
                        let is_empty = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.row_count == 0
                        };
                        tab.empty_box.set_visible(is_empty);
                        window.show_toast(&gettext("Failed to load shared content"));
                    }
                }
            }
        ));
    }
}

fn build_rows_for_message(
    kind: SharedListKind,
    window: &ChatInfoWindow,
    session: &model::ClientStateSession,
    msg: &tdlib::types::Message,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> Vec<adw::ActionRow> {
    match kind {
        SharedListKind::Files => build_file_row(window, session, msg, gen_rc, expected_gen)
            .into_iter()
            .collect(),
        SharedListKind::Links => build_link_rows(window, msg),
        SharedListKind::Audio => build_audio_row(window, session, msg, gen_rc, expected_gen)
            .into_iter()
            .collect(),
        SharedListKind::Voice => build_voice_row(window, session, msg, gen_rc, expected_gen)
            .into_iter()
            .collect(),
    }
}

fn build_file_row(
    window: &ChatInfoWindow,
    session: &model::ClientStateSession,
    msg: &tdlib::types::Message,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> Option<adw::ActionRow> {
    let tdlib::enums::MessageContent::MessageDocument(data) = &msg.content else {
        return None;
    };
    let doc = &data.document;
    let file = &doc.document;

    let file_name = if doc.file_name.trim().is_empty() {
        gettext("Document")
    } else {
        doc.file_name.clone()
    };

    let size_bytes = if file.size > 0 {
        file.size
    } else {
        file.expected_size
    };
    let date_str = format_message_date(msg.date);
    let subtitle = if date_str.is_empty() {
        format_file_size(size_bytes)
    } else {
        format!("{} · {}", format_file_size(size_bytes), date_str)
    };

    let row = adw::ActionRow::builder()
        .title(&file_name)
        .subtitle(&subtitle)
        .activatable(true)
        .build();
    row.set_use_markup(false);

    let icon = gtk::Image::builder()
        .icon_name("text-x-generic-symbolic")
        .pixel_size(24)
        .css_classes(["dim-label"])
        .build();
    row.add_prefix(&icon);

    attach_file_open_action(&row, window, session, file.clone(), gen_rc, expected_gen);
    Some(row)
}

fn build_link_rows(window: &ChatInfoWindow, msg: &tdlib::types::Message) -> Vec<adw::ActionRow> {
    let links = extract_links_from_message(msg);
    let date_str = format_message_date(msg.date);

    links
        .into_iter()
        .map(|link| {
            let subtitle = if !link.snippet.is_empty() && link.snippet != link.url {
                if date_str.is_empty() {
                    format!("{}\n{}", link.url, link.snippet)
                } else {
                    format!("{} · {}\n{}", link.url, date_str, link.snippet)
                }
            } else if date_str.is_empty() {
                link.url.clone()
            } else {
                format!("{} · {}", link.url, date_str)
            };

            let row = adw::ActionRow::builder()
                .title(&link.title)
                .subtitle(&subtitle)
                .subtitle_lines(2)
                .activatable(true)
                .build();
            row.set_use_markup(false);

            let icon = gtk::Image::builder()
                .icon_name("web-browser-symbolic")
                .pixel_size(22)
                .css_classes(["dim-label"])
                .build();
            row.add_prefix(&icon);

            let copy_btn = gtk::Button::builder()
                .icon_name("edit-copy-symbolic")
                .valign(gtk::Align::Center)
                .tooltip_text(gettext("Copy Link"))
                .css_classes(["flat"])
                .build();
            let copy_url = link.url.clone();
            copy_btn.connect_clicked(clone!(
                #[weak]
                window,
                move |btn| {
                    btn.clipboard().set_text(&copy_url);
                    window.show_toast(&gettext("Link copied to clipboard"));
                }
            ));
            row.add_suffix(&copy_btn);

            let open_url = link.url;
            row.connect_activated(clone!(
                #[weak]
                window,
                move |_| {
                    open_external_uri(Some(window.upcast_ref::<gtk::Window>()), &open_url);
                }
            ));

            row
        })
        .collect()
}

fn build_audio_row(
    window: &ChatInfoWindow,
    session: &model::ClientStateSession,
    msg: &tdlib::types::Message,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> Option<adw::ActionRow> {
    let tdlib::enums::MessageContent::MessageAudio(data) = &msg.content else {
        return None;
    };
    let audio = &data.audio;
    let file = &audio.audio;

    let title = if !audio.title.trim().is_empty() {
        audio.title.clone()
    } else if !audio.file_name.trim().is_empty() {
        audio.file_name.clone()
    } else {
        gettext("Unknown Track")
    };

    let performer = if !audio.performer.trim().is_empty() {
        audio.performer.clone()
    } else {
        gettext("Unknown Artist")
    };

    let duration_str = format_duration(audio.duration);
    let size_bytes = if file.size > 0 {
        file.size
    } else {
        file.expected_size
    };
    let subtitle = if size_bytes > 0 {
        format!(
            "{} · {} · {}",
            performer,
            duration_str,
            format_file_size(size_bytes)
        )
    } else {
        format!("{} · {}", performer, duration_str)
    };

    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(&subtitle)
        .activatable(true)
        .build();
    row.set_use_markup(false);

    let icon = gtk::Image::builder()
        .icon_name("audio-x-generic-symbolic")
        .pixel_size(24)
        .css_classes(["dim-label"])
        .build();
    row.add_prefix(&icon);

    attach_file_open_action(&row, window, session, file.clone(), gen_rc, expected_gen);
    Some(row)
}

fn build_voice_row(
    window: &ChatInfoWindow,
    session: &model::ClientStateSession,
    msg: &tdlib::types::Message,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> Option<adw::ActionRow> {
    let tdlib::enums::MessageContent::MessageVoiceNote(data) = &msg.content else {
        return None;
    };
    let voice = &data.voice_note;
    let file = &voice.voice;

    let duration_str = format_duration(voice.duration);
    let date_str = format_message_date(msg.date);
    let subtitle = if date_str.is_empty() {
        duration_str
    } else {
        format!("{} · {}", duration_str, date_str)
    };

    let row = adw::ActionRow::builder()
        .title(gettext("Voice Message"))
        .subtitle(&subtitle)
        .activatable(true)
        .build();
    row.set_use_markup(false);

    let icon = gtk::Image::builder()
        .icon_name("audio-input-microphone-symbolic")
        .pixel_size(24)
        .css_classes(["dim-label"])
        .build();
    row.add_prefix(&icon);

    resolve_sender_title(&row, session, msg.sender_id.clone(), gen_rc, expected_gen);
    attach_file_open_action(&row, window, session, file.clone(), gen_rc, expected_gen);
    Some(row)
}

fn resolve_sender_title(
    row: &adw::ActionRow,
    session: &model::ClientStateSession,
    sender_id: tdlib::enums::MessageSender,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) {
    let client_id = session.client_().id();
    let gen_rc = gen_rc.clone();

    match sender_id {
        tdlib::enums::MessageSender::User(u) => {
            let user_id = u.user_id;
            utils::spawn(clone!(
                #[weak]
                row,
                #[weak]
                session,
                async move {
                    if let Ok(tdlib::enums::User::User(td_user)) =
                        tdlib::functions::get_user(user_id, client_id).await
                    {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        let user = session.upsert_user(td_user);
                        let name = strings::user_display_name(&user, true);
                        if !name.is_empty() {
                            row.set_title(&name);
                        }
                    }
                }
            ));
        }
        tdlib::enums::MessageSender::Chat(c) => {
            if let Some(chat) = session.try_chat(c.chat_id) {
                if !chat.title().is_empty() {
                    row.set_title(&chat.title());
                    return;
                }
            }
            let sender_chat_id = c.chat_id;
            utils::spawn(clone!(
                #[weak]
                row,
                async move {
                    if let Ok(tdlib::enums::Chat::Chat(td_chat)) =
                        tdlib::functions::get_chat(sender_chat_id, client_id).await
                    {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        if !td_chat.title.is_empty() {
                            row.set_title(&td_chat.title);
                        }
                    }
                }
            ));
        }
    }
}

fn attach_file_open_action(
    row: &adw::ActionRow,
    window: &ChatInfoWindow,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) {
    let is_downloaded = file.local.is_downloading_completed && !file.local.path.is_empty();
    let local_path = Rc::new(RefCell::new(if is_downloaded {
        Some(file.local.path.clone())
    } else {
        None
    }));
    let is_downloading = Rc::new(Cell::new(false));

    let suffix_stack = gtk::Stack::builder()
        .valign(gtk::Align::Center)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();

    let status_icon = gtk::Image::builder()
        .icon_name(if is_downloaded {
            "document-open-symbolic"
        } else {
            "folder-download-symbolic"
        })
        .css_classes(["dim-label"])
        .build();
    let dl_spinner = gtk::Spinner::new();

    suffix_stack.add_named(&status_icon, Some("icon"));
    suffix_stack.add_named(&dl_spinner, Some("spinner"));
    suffix_stack.set_visible_child_name("icon");
    row.add_suffix(&suffix_stack);

    let file_id = file.id;
    let gen_rc = gen_rc.clone();

    row.connect_activated(clone!(
        #[weak]
        window,
        #[weak]
        session,
        #[weak]
        suffix_stack,
        #[weak]
        status_icon,
        #[weak]
        dl_spinner,
        move |_| {
            if let Some(path) = local_path.borrow().as_deref() {
                open_local_file(Some(window.upcast_ref::<gtk::Window>()), path);
                return;
            }

            if is_downloading.get() {
                return;
            }
            is_downloading.set(true);
            dl_spinner.start();
            suffix_stack.set_visible_child_name("spinner");

            let local_path_ref = local_path.clone();
            let is_downloading_ref = is_downloading.clone();
            let gen_clone = gen_rc.clone();

            utils::spawn(clone!(
                #[weak]
                window,
                #[weak]
                session,
                #[weak]
                suffix_stack,
                #[weak]
                status_icon,
                #[weak]
                dl_spinner,
                async move {
                    let res = session.download_file(file_id).await;
                    is_downloading_ref.set(false);

                    if gen_clone.get() != expected_gen {
                        return;
                    }

                    dl_spinner.stop();
                    suffix_stack.set_visible_child_name("icon");

                    match res {
                        Ok(downloaded) if !downloaded.local.path.is_empty() => {
                            let path = downloaded.local.path;
                            local_path_ref.replace(Some(path.clone()));
                            status_icon.set_icon_name(Some("document-open-symbolic"));
                            open_local_file(Some(window.upcast_ref::<gtk::Window>()), &path);
                        }
                        Ok(_) => {
                            window.show_toast(&gettext("Downloaded file path is unavailable"));
                        }
                        Err(err) => {
                            log::warn!("Failed to download file {file_id}: {err:?}");
                            window.show_toast(&gettext("Failed to download file"));
                        }
                    }
                }
            ));
        }
    ));
}
