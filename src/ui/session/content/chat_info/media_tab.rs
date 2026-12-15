use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;

use super::helpers::format_duration;
use super::ChatInfoWindow;
use crate::model;
use crate::services::texture_cache;
use crate::ui;
use crate::utils;

const MEDIA_PAGE_SIZE: i32 = 30;
const THUMB_MAX_SIZE: u32 = 320;
const TILE_SIZE: i32 = 148;

#[derive(Debug, Default)]
struct MediaTabState {
    loaded_initial: bool,
    is_loading: bool,
    next_from_message_id: i64,
    has_more: bool,
    seen_ids: HashSet<i64>,
}

#[derive(Clone, Debug)]
pub(crate) struct MediaTab {
    root: gtk::Box,
    flow_box: gtk::FlowBox,
    spinner: gtk::Spinner,
    empty_box: gtk::Box,
    load_more_btn: gtk::Button,
    state: Rc<RefCell<MediaTabState>>,
}

impl MediaTab {
    pub(crate) fn new(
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

        let flow_box = gtk::FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(3)
            .max_children_per_line(3)
            .column_spacing(4)
            .row_spacing(4)
            .selection_mode(gtk::SelectionMode::None)
            .valign(gtk::Align::Start)
            .build();

        let spinner = gtk::Spinner::builder()
            .halign(gtk::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .visible(false)
            .build();

        let empty_box = build_empty_state(
            "image-x-generic-symbolic",
            &gettext("No Shared Media"),
            &gettext("Photos and videos shared in this chat will appear here."),
        );
        empty_box.set_visible(false);

        let load_more_btn = gtk::Button::builder()
            .label(gettext("Load More"))
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .visible(false)
            .build();

        root.append(&flow_box);
        root.append(&spinner);
        root.append(&empty_box);
        root.append(&load_more_btn);

        let tab = Self {
            root,
            flow_box,
            spinner,
            empty_box,
            load_more_btn: load_more_btn.clone(),
            state: Rc::new(RefCell::new(MediaTabState::default())),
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

        self.spinner.set_visible(true);
        self.spinner.start();
        self.load_more_btn.set_sensitive(false);

        let tab = self.clone();
        let gen_rc = generation.clone();

        utils::spawn(clone!(
            #[weak]
            window,
            #[weak]
            chat,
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
                    MEDIA_PAGE_SIZE,
                    Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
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
                        let mut added = 0usize;

                        for td_msg in found.messages {
                            let is_new = tab.state.borrow_mut().seen_ids.insert(td_msg.id);
                            if !is_new {
                                continue;
                            }

                            if let Some(tile) =
                                build_media_tile(&window, &chat, &session, td_msg, &gen_rc, expected_gen)
                            {
                                tab.flow_box.append(&tile);
                                added += 1;
                            }
                        }

                        let (has_more, is_empty) = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.next_from_message_id = next_id;
                            state.has_more = next_id != 0 && added > 0;
                            (state.has_more, state.seen_ids.is_empty())
                        };

                        tab.load_more_btn.set_visible(has_more);
                        tab.empty_box.set_visible(is_empty);
                    }
                    Err(err) => {
                        log::warn!("Failed to load shared media: {err:?}");
                        let is_empty = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.seen_ids.is_empty()
                        };
                        tab.empty_box.set_visible(is_empty);
                        window.show_toast(&gettext("Failed to load shared media"));
                    }
                }
            }
        ));
    }
}

fn build_media_tile(
    window: &ChatInfoWindow,
    chat: &model::Chat,
    session: &model::ClientStateSession,
    td_msg: tdlib::types::Message,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> Option<gtk::Widget> {
    let (minithumbnail, thumb_file, duration_text) = match &td_msg.content {
        tdlib::enums::MessageContent::MessagePhoto(data) => {
            let best = pick_photo_thumbnail(&data.photo)?;
            (
                data.photo.minithumbnail.as_ref().map(|m| m.data.clone()),
                Some(best.photo.clone()),
                None,
            )
        }
        tdlib::enums::MessageContent::MessageVideo(data) => {
            let thumb = data
                .video
                .thumbnail
                .as_ref()
                .filter(|t| {
                    matches!(
                        t.format,
                        tdlib::enums::ThumbnailFormat::Jpeg
                            | tdlib::enums::ThumbnailFormat::Png
                            | tdlib::enums::ThumbnailFormat::Webp
                    )
                })
                .map(|t| t.file.clone())
                .or_else(|| {
                    data.cover
                        .as_ref()
                        .and_then(pick_photo_thumbnail)
                        .map(|s| s.photo.clone())
                });
            (
                data.video.minithumbnail.as_ref().map(|m| m.data.clone()),
                thumb,
                Some(format_duration(data.video.duration)),
            )
        }
        _ => return None,
    };

    let overlay = gtk::Overlay::builder()
        .width_request(TILE_SIZE)
        .height_request(TILE_SIZE)
        .overflow(gtk::Overflow::Hidden)
        .build();

    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .hexpand(true)
        .vexpand(true)
        .build();

    if let Some(mini) = minithumbnail.as_deref() {
        if let Some(tex) = texture_cache::get_or_decode_minithumbnail(mini) {
            picture.set_paintable(Some(&tex));
        }
    }

    overlay.set_child(Some(&picture));

    if let Some(duration) = duration_text {
        let badge = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(6)
            .margin_bottom(6)
            .css_classes(["osd"])
            .build();

        let play_icon = gtk::Image::builder()
            .icon_name("media-playback-start-symbolic")
            .pixel_size(12)
            .margin_start(6)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        let dur_label = gtk::Label::builder()
            .label(&duration)
            .css_classes(["caption", "numeric"])
            .margin_end(6)
            .margin_top(2)
            .margin_bottom(2)
            .build();

        badge.append(&play_icon);
        badge.append(&dur_label);
        overlay.add_overlay(&badge);
    }

    if let Some(file) = thumb_file {
        load_tile_texture(&picture, session, file, gen_rc, expected_gen);
    }

    let btn = gtk::Button::builder()
        .child(&overlay)
        .css_classes(["flat"])
        .overflow(gtk::Overflow::Hidden)
        .build();

    btn.connect_clicked(clone!(
        #[weak]
        window,
        #[weak]
        chat,
        move |_| {
            let model_msg = model::Message::new(&chat, td_msg.clone());
            ui::MediaViewer::open_message(Some(window.upcast_ref::<gtk::Window>()), &model_msg);
        }
    ));

    Some(btn.upcast())
}

fn pick_photo_thumbnail(photo: &tdlib::types::Photo) -> Option<&tdlib::types::PhotoSize> {
    photo
        .sizes
        .iter()
        .find(|s| s.width.max(s.height) >= 240)
        .or_else(|| photo.sizes.last())
}

fn load_tile_texture(
    picture: &gtk::Picture,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) {
    let file_id = file.id;
    if let Some(cached) = texture_cache::get_cached_file(file_id, THUMB_MAX_SIZE) {
        picture.set_paintable(Some(&cached));
        return;
    }

    let gen_rc = gen_rc.clone();
    utils::spawn(clone!(
        #[weak]
        picture,
        #[weak]
        session,
        async move {
            let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
                file.local.path
            } else {
                match session.download_file(file_id).await {
                    Ok(downloaded) if !downloaded.local.path.is_empty() => downloaded.local.path,
                    Ok(_) => return,
                    Err(err) => {
                        log::debug!("Media thumbnail download failed (file_id={file_id}): {err:?}");
                        return;
                    }
                }
            };

            if gen_rc.get() != expected_gen {
                return;
            }

            if let Some(texture) =
                texture_cache::load_file_texture(file_id, path, THUMB_MAX_SIZE).await
            {
                if gen_rc.get() == expected_gen {
                    picture.set_paintable(Some(&texture));
                }
            }
        }
    ));
}

pub(super) fn build_empty_state(icon_name: &str, title: &str, subtitle: &str) -> gtk::Box {
    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(32)
        .margin_bottom(32)
        .build();

    let icon = gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(40)
        .css_classes(["dim-label"])
        .build();
    let title_label = gtk::Label::builder()
        .label(title)
        .css_classes(["title-4", "dim-label"])
        .build();
    let subtitle_label = gtk::Label::builder()
        .label(subtitle)
        .css_classes(["caption", "dim-label"])
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();

    container.append(&icon);
    container.append(&title_label);
    container.append(&subtitle_label);
    container
}
