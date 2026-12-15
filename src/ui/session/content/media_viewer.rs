use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::services::texture_cache;
use crate::utils;

#[derive(Clone, Debug)]
enum ViewerMediaKind {
    Photo {
        file_id: i32,
        width: i32,
        height: i32,
        minithumbnail: Option<String>,
        local_path: Option<String>,
    },
    Video {
        file_id: i32,
        width: i32,
        height: i32,
        #[allow(dead_code)]
        duration: i32,
        file_name: String,
        minithumbnail: Option<String>,
        local_path: Option<String>,
        is_animation: bool,
    },
}

#[derive(Clone, Debug)]
struct ViewerMediaItem {
    message_id: i64,
    date: i32,
    caption_markup: String,
    kind: ViewerMediaKind,
}

impl ViewerMediaItem {
    fn from_td_message(msg: &tdlib::types::Message) -> Option<Self> {
        Self::from_parts(msg.id, msg.date, &msg.content)
    }

    fn from_model_message(msg: &model::Message) -> Option<Self> {
        msg.with_content(|content| Self::from_parts(msg.id(), msg.date(), content))
    }

    fn from_parts(
        message_id: i64,
        date: i32,
        content: &tdlib::enums::MessageContent,
    ) -> Option<Self> {
        let kind = match content {
            tdlib::enums::MessageContent::MessagePhoto(data) => {
                let best = data.photo.sizes.last()?;
                let local_path = if best.photo.local.is_downloading_completed
                    && !best.photo.local.path.is_empty()
                {
                    Some(best.photo.local.path.clone())
                } else {
                    None
                };
                ViewerMediaKind::Photo {
                    file_id: best.photo.id,
                    width: best.width,
                    height: best.height,
                    minithumbnail: data.photo.minithumbnail.as_ref().map(|m| m.data.clone()),
                    local_path,
                }
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                let local_path = if data.video.video.local.is_downloading_completed
                    && !data.video.video.local.path.is_empty()
                {
                    Some(data.video.video.local.path.clone())
                } else {
                    None
                };
                ViewerMediaKind::Video {
                    file_id: data.video.video.id,
                    width: data.video.width,
                    height: data.video.height,
                    duration: data.video.duration,
                    file_name: data.video.file_name.clone(),
                    minithumbnail: data.video.minithumbnail.as_ref().map(|m| m.data.clone()),
                    local_path,
                    is_animation: false,
                }
            }
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                let local_path = if data.animation.animation.local.is_downloading_completed
                    && !data.animation.animation.local.path.is_empty()
                {
                    Some(data.animation.animation.local.path.clone())
                } else {
                    None
                };
                ViewerMediaKind::Video {
                    file_id: data.animation.animation.id,
                    width: data.animation.width,
                    height: data.animation.height,
                    duration: data.animation.duration,
                    file_name: data.animation.file_name.clone(),
                    minithumbnail: data
                        .animation
                        .minithumbnail
                        .as_ref()
                        .map(|m| m.data.clone()),
                    local_path,
                    is_animation: true,
                }
            }
            _ => return None,
        };

        let caption_markup = match content {
            tdlib::enums::MessageContent::MessagePhoto(data) => {
                utils::parse_formatted_text(data.caption.clone())
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                utils::parse_formatted_text(data.caption.clone())
            }
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                utils::parse_formatted_text(data.caption.clone())
            }
            _ => String::new(),
        };

        Some(Self {
            message_id,
            date,
            caption_markup,
            kind,
        })
    }

    fn natural_size(&self) -> (i32, i32) {
        match &self.kind {
            ViewerMediaKind::Photo { width, height, .. }
            | ViewerMediaKind::Video { width, height, .. } => ((*width).max(1), (*height).max(1)),
        }
    }

    fn suggested_filename(&self) -> String {
        match &self.kind {
            ViewerMediaKind::Photo { local_path, .. } => local_path
                .as_deref()
                .and_then(|p| std::path::Path::new(p).file_name())
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("photo_{}.jpg", self.message_id)),
            ViewerMediaKind::Video {
                file_name,
                local_path,
                is_animation,
                ..
            } => {
                if !file_name.is_empty() {
                    file_name.clone()
                } else {
                    local_path
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).file_name())
                        .and_then(|n| n.to_str())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| {
                            if *is_animation {
                                format!("animation_{}.mp4", self.message_id)
                            } else {
                                format!("video_{}.mp4", self.message_id)
                            }
                        })
                }
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MediaViewer {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) items: RefCell<Vec<ViewerMediaItem>>,
        pub(super) current_index: Cell<usize>,
        pub(super) load_generation: Cell<u64>,
        pub(super) gallery_generation: Cell<u64>,
        pub(super) zoom_factor: Cell<f64>,
        pub(super) fit_to_window: Cell<bool>,
        pub(super) is_loading_older: Cell<bool>,
        pub(super) is_loading_newer: Cell<bool>,
        pub(super) has_more_older: Cell<bool>,
        pub(super) has_more_newer: Cell<bool>,
        pub(super) updating_scale: Cell<bool>,
        pub(super) arrows_hidden_by_swipe: Cell<bool>,
        pub(super) has_active_video: Cell<bool>,
        pub(super) media_file: RefCell<Option<crate::ui::PlayerStream>>,
        pub(super) media_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) current_local_path: RefCell<Option<String>>,

        pub(super) toast_overlay: RefCell<Option<adw::ToastOverlay>>,
        pub(super) window_title: RefCell<Option<adw::WindowTitle>>,
        pub(super) picture: RefCell<Option<gtk::Picture>>,
        pub(super) spinner: RefCell<Option<adw::Spinner>>,
        pub(super) prev_button: RefCell<Option<gtk::Button>>,
        pub(super) next_button: RefCell<Option<gtk::Button>>,
        pub(super) zoom_fit_button: RefCell<Option<gtk::Button>>,
        pub(super) save_button: RefCell<Option<gtk::Button>>,
        pub(super) caption_label: RefCell<Option<gtk::Label>>,
        pub(super) caption_box: RefCell<Option<gtk::Box>>,
        pub(super) video_controls: RefCell<Option<gtk::Box>>,
        pub(super) play_pause_button: RefCell<Option<gtk::Button>>,
        pub(super) mute_button: RefCell<Option<gtk::Button>>,
        pub(super) seek_scale: RefCell<Option<gtk::Scale>>,
        pub(super) time_label: RefCell<Option<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaViewer {
        const NAME: &'static str = "PaplMediaViewer";
        type Type = super::MediaViewer;
        type ParentType = adw::Window;
    }

    impl ObjectImpl for MediaViewer {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.set_default_size(960, 720);
            obj.set_modal(true);
            obj.add_css_class("media-viewer");

            self.zoom_factor.set(1.0);
            self.fit_to_window.set(true);
            self.has_more_older.set(true);
            self.has_more_newer.set(true);

            obj.build_ui();
            obj.setup_shortcuts();
        }

        fn dispose(&self) {
            self.obj().clear_media();
            if let Some(media) = self.media_file.take() {
                for handler_id in self.media_handlers.borrow_mut().drain(..) {
                    media.disconnect(handler_id);
                }
                media.unload();
            }
        }
    }

    impl WidgetImpl for MediaViewer {}

    impl WindowImpl for MediaViewer {
        fn close_request(&self) -> glib::Propagation {
            self.obj().pause_media();
            self.parent_close_request()
        }
    }

    impl AdwWindowImpl for MediaViewer {}
}

glib::wrapper! {
    pub(crate) struct MediaViewer(ObjectSubclass<imp::MediaViewer>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl MediaViewer {
    pub(crate) fn new(parent: Option<&gtk::Window>) -> Self {
        glib::Object::builder()
            .property("transient-for", parent)
            .build()
    }

    pub(crate) fn open_message(parent: Option<&gtk::Window>, message: &model::Message) -> Self {
        let viewer = Self::new(parent);
        viewer.set_message(message);
        viewer.present();
        viewer
    }

    pub(crate) fn set_message(&self, message: &model::Message) {
        let Some(initial_item) = ViewerMediaItem::from_model_message(message) else {
            return;
        };

        let imp = self.imp();
        let chat = message.chat_();
        let session = chat.session_();
        let topic_id = message.forum_topic_id().map(|forum_topic_id| {
            tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum { forum_topic_id })
        });
        imp.session.set(Some(&session));
        imp.chat.set(Some(&chat));
        imp.topic_id.replace(topic_id.clone());
        imp.gallery_generation
            .set(imp.gallery_generation.get().wrapping_add(1));
        imp.has_more_older.set(true);
        imp.has_more_newer.set(true);
        imp.is_loading_older.set(false);
        imp.is_loading_newer.set(false);

        let target_id = initial_item.message_id;
        {
            let mut items = imp.items.borrow_mut();
            items.clear();
            items.push(initial_item);
        }
        imp.current_index.set(0);

        self.show_current_item();
        self.load_initial_gallery(&chat, target_id, topic_id);
    }

    pub(crate) fn pause_media(&self) {
        if !self.imp().has_active_video.get() {
            return;
        }
        let media = self.imp().media_file.borrow().clone();
        if let Some(media) = media {
            media.pause();
        }
    }

    fn clear_media(&self) {
        self.imp().has_active_video.set(false);
        if let Some(media) = self.imp().media_file.borrow().as_ref() {
            media.unload();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let window_title = adw::WindowTitle::new(&gettext("Media Viewer"), "");
        let header_bar = adw::HeaderBar::builder()
            .title_widget(&window_title)
            .build();

        let zoom_out_btn = gtk::Button::builder()
            .icon_name("zoom-out-symbolic")
            .tooltip_text(gettext("Zoom Out"))
            .build();
        zoom_out_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.zoom_out()
        ));

        let zoom_fit_btn = gtk::Button::builder()
            .label(gettext("Fit"))
            .tooltip_text(gettext("Fit to Window"))
            .build();
        zoom_fit_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.zoom_fit()
        ));

        let zoom_in_btn = gtk::Button::builder()
            .icon_name("zoom-in-symbolic")
            .tooltip_text(gettext("Zoom In"))
            .build();
        zoom_in_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.zoom_in()
        ));

        let zoom_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        zoom_box.add_css_class("linked");
        zoom_box.append(&zoom_out_btn);
        zoom_box.append(&zoom_fit_btn);
        zoom_box.append(&zoom_in_btn);
        header_bar.pack_start(&zoom_box);

        let save_btn = gtk::Button::builder()
            .icon_name("document-save-as-symbolic")
            .tooltip_text(gettext("Save As…"))
            .sensitive(false)
            .build();
        save_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.save_as()
        ));
        header_bar.pack_end(&save_btn);

        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Contain)
            .hexpand(true)
            .vexpand(true)
            .build();

        let double_click = gtk::GestureClick::new();
        double_click.set_button(gdk::BUTTON_PRIMARY);
        double_click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, n_press, _, _| {
                if n_press == 2 {
                    obj.toggle_fit_or_actual();
                }
            }
        ));
        picture.add_controller(double_click);

        let scrolled = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .child(&picture)
            .build();

        let scroll_ctrl = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll_ctrl.connect_scroll(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |ctrl, _dx, dy| {
                let state = ctrl.current_event_state();
                if state.contains(gdk::ModifierType::CONTROL_MASK) {
                    if dy < 0.0 {
                        obj.zoom_in();
                    } else if dy > 0.0 {
                        obj.zoom_out();
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        scrolled.add_controller(scroll_ctrl);

        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(36)
            .height_request(36)
            .visible(false)
            .build();

        let prev_btn = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(gettext("Previous Media"))
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .visible(false)
            .build();
        prev_btn.add_css_class("circular");
        prev_btn.add_css_class("osd");
        prev_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.navigate_prev()
        ));

        let next_btn = gtk::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(gettext("Next Media"))
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .margin_end(12)
            .visible(false)
            .build();
        next_btn.add_css_class("circular");
        next_btn.add_css_class("osd");
        next_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.navigate_next()
        ));

        // Bottom overlay: video transport bar + caption
        let bottom_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(16)
            .margin_start(24)
            .margin_end(24)
            .build();

        let video_controls = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        video_controls.add_css_class("osd");
        video_controls.add_css_class("toolbar");
        video_controls.set_margin_start(8);
        video_controls.set_margin_end(8);

        let play_pause_btn = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text(gettext("Play / Pause"))
            .build();
        play_pause_btn.add_css_class("flat");
        play_pause_btn.add_css_class("circular");
        play_pause_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_video_play_pause()
        ));

        let seek_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        seek_scale.set_draw_value(false);
        seek_scale.set_width_request(240);
        seek_scale.set_hexpand(true);
        seek_scale.connect_value_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |scale| {
                let imp = obj.imp();
                if imp.updating_scale.get() || !imp.has_active_video.get() {
                    return;
                }
                let media = imp.media_file.borrow().clone();
                if let Some(media) = media {
                    let duration = media.duration();
                    if duration > 0 {
                        let target = ((scale.value().clamp(0.0, 1.0)) * duration as f64) as i64;
                        media.seek(target);
                    }
                }
            }
        ));

        let time_label = gtk::Label::builder()
            .label("0:00 / 0:00")
            .margin_end(4)
            .build();
        time_label.add_css_class("numeric");
        time_label.add_css_class("caption");

        let mute_btn = gtk::Button::builder()
            .icon_name("audio-volume-high-symbolic")
            .tooltip_text(gettext("Mute / Unmute"))
            .build();
        mute_btn.add_css_class("flat");
        mute_btn.add_css_class("circular");
        mute_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_video_mute()
        ));

        video_controls.append(&play_pause_btn);
        video_controls.append(&seek_scale);
        video_controls.append(&time_label);
        video_controls.append(&mute_btn);

        let caption_label = gtk::Label::builder()
            .use_markup(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(64)
            .justify(gtk::Justification::Center)
            .selectable(true)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(12)
            .margin_end(12)
            .build();
        caption_label.connect_activate_link(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, uri| {
                if let Some(session) = obj.imp().session.upgrade() {
                    crate::services::link_handler::open_url(&obj, &session, uri.to_owned());
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        let caption_box = gtk::Box::builder()
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        caption_box.add_css_class("osd");
        caption_box.append(&caption_label);

        bottom_box.append(&video_controls);
        bottom_box.append(&caption_box);

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&scrolled));
        overlay.add_overlay(&spinner);
        overlay.add_overlay(&prev_btn);
        overlay.add_overlay(&next_btn);
        overlay.add_overlay(&bottom_box);

        // Horizontal swipe navigation (touch & touchpad) when fitted to window;
        // hides arrow buttons during swipe until the pointer moves again.
        let swipe = gtk::GestureSwipe::new();
        swipe.connect_swipe(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, vx, vy| {
                if !obj.imp().fit_to_window.get() {
                    return;
                }
                if vx.abs() < 120.0 || vx.abs() <= vy.abs() {
                    return;
                }
                obj.imp().arrows_hidden_by_swipe.set(true);
                if vx < 0.0 {
                    obj.navigate_next();
                } else {
                    obj.navigate_prev();
                }
            }
        ));
        scrolled.add_controller(swipe);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| {
                if obj.imp().arrows_hidden_by_swipe.replace(false) {
                    obj.update_navigation_ui();
                }
            }
        ));
        overlay.add_controller(motion);

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header_bar);
        toolbar_view.set_content(Some(&overlay));

        let toast_overlay = adw::ToastOverlay::new();
        toast_overlay.set_child(Some(&toolbar_view));

        self.set_content(Some(&toast_overlay));

        imp.toast_overlay.replace(Some(toast_overlay));
        imp.window_title.replace(Some(window_title));
        imp.picture.replace(Some(picture));
        imp.spinner.replace(Some(spinner));
        imp.prev_button.replace(Some(prev_btn));
        imp.next_button.replace(Some(next_btn));
        imp.zoom_fit_button.replace(Some(zoom_fit_btn));
        imp.save_button.replace(Some(save_btn));
        imp.caption_label.replace(Some(caption_label));
        imp.caption_box.replace(Some(caption_box));
        imp.video_controls.replace(Some(video_controls));
        imp.play_pause_button.replace(Some(play_pause_btn));
        imp.mute_button.replace(Some(mute_btn));
        imp.seek_scale.replace(Some(seek_scale));
        imp.time_label.replace(Some(time_label));
    }

    fn setup_shortcuts(&self) {
        let key_ctrl = gtk::EventControllerKey::new();
        key_ctrl.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifier| {
                match key {
                    gdk::Key::Escape => {
                        obj.pause_media();
                        obj.close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::w if modifier.contains(gdk::ModifierType::CONTROL_MASK) => {
                        obj.pause_media();
                        obj.close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::Left => {
                        obj.navigate_prev();
                        glib::Propagation::Stop
                    }
                    gdk::Key::Right => {
                        obj.navigate_next();
                        glib::Propagation::Stop
                    }
                    gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => {
                        obj.zoom_in();
                        glib::Propagation::Stop
                    }
                    gdk::Key::minus | gdk::Key::KP_Subtract => {
                        obj.zoom_out();
                        glib::Propagation::Stop
                    }
                    gdk::Key::_0 | gdk::Key::KP_0 => {
                        obj.zoom_fit();
                        glib::Propagation::Stop
                    }
                    gdk::Key::space => {
                        if obj.imp().has_active_video.get() {
                            obj.toggle_video_play_pause();
                            return glib::Propagation::Stop;
                        }
                        glib::Propagation::Proceed
                    }
                    _ => glib::Propagation::Proceed,
                }
            }
        ));
        self.add_controller(key_ctrl);
    }

    fn load_initial_gallery(
        &self,
        chat: &model::Chat,
        anchor_message_id: i64,
        topic_id: Option<tdlib::enums::MessageTopic>,
    ) {
        let target_chat_id = chat.id();
        let gallery_gen = self.imp().gallery_generation.get();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let res = chat
                    .search_messages(
                        topic_id.clone(),
                        String::new(),
                        anchor_message_id,
                        -25,
                        50,
                        Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
                    )
                    .await;

                if obj.imp().gallery_generation.get() != gallery_gen
                    || obj.imp().chat.upgrade().is_none_or(|c| c.id() != target_chat_id)
                    || *obj.imp().topic_id.borrow() != topic_id
                {
                    return;
                }

                match res {
                    Ok(found) => {
                        obj.merge_gallery_messages(found.messages, Some(anchor_message_id));
                    }
                    Err(e) => {
                        log::warn!("MediaViewer search_chat_messages failed: {e:?}");
                    }
                }
            }
        ));
    }

    fn merge_gallery_messages(
        &self,
        td_messages: Vec<tdlib::types::Message>,
        focus_message_id: Option<i64>,
    ) {
        let imp = self.imp();
        let active_msg_id = focus_message_id.or_else(|| {
            let items = imp.items.borrow();
            items.get(imp.current_index.get()).map(|i| i.message_id)
        });

        let new_index = {
            let mut items = imp.items.borrow_mut();
            for td_msg in td_messages {
                if let Some(item) = ViewerMediaItem::from_td_message(&td_msg) {
                    if !items.iter().any(|existing| existing.message_id == item.message_id) {
                        items.push(item);
                    }
                }
            }
            items.sort_by_key(|i| i.message_id);

            active_msg_id
                .and_then(|id| items.iter().position(|i| i.message_id == id))
                .unwrap_or(0)
        };

        imp.current_index.set(new_index);
        self.update_navigation_ui();
    }

    fn maybe_load_more_older(&self) {
        let imp = self.imp();
        if imp.is_loading_older.get() || !imp.has_more_older.get() {
            return;
        }
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let oldest_id = {
            let items = imp.items.borrow();
            items.first().map(|i| i.message_id)
        };
        let Some(from_id) = oldest_id else {
            return;
        };

        imp.is_loading_older.set(true);
        let target_chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();
        let gallery_gen = imp.gallery_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let res = chat
                    .search_messages(
                        topic_id.clone(),
                        String::new(),
                        from_id,
                        0,
                        30,
                        Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
                    )
                    .await;

                if obj.imp().gallery_generation.get() != gallery_gen
                    || obj.imp().chat.upgrade().is_none_or(|c| c.id() != target_chat_id)
                    || *obj.imp().topic_id.borrow() != topic_id
                {
                    return;
                }

                obj.imp().is_loading_older.set(false);
                if let Ok(found) = res {
                    let count_before = obj.imp().items.borrow().len();
                    if found.next_from_message_id == 0 || found.messages.is_empty() {
                        obj.imp().has_more_older.set(false);
                    }
                    obj.merge_gallery_messages(found.messages, None);
                    if obj.imp().items.borrow().len() == count_before {
                        obj.imp().has_more_older.set(false);
                    }
                }
            }
        ));
    }

    fn maybe_load_more_newer(&self) {
        let imp = self.imp();
        if imp.is_loading_newer.get() || !imp.has_more_newer.get() {
            return;
        }
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let newest_id = {
            let items = imp.items.borrow();
            items.last().map(|i| i.message_id)
        };
        let Some(from_id) = newest_id else {
            return;
        };

        imp.is_loading_newer.set(true);
        let target_chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();
        let gallery_gen = imp.gallery_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let res = chat
                    .search_messages(
                        topic_id.clone(),
                        String::new(),
                        from_id,
                        -30,
                        30,
                        Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
                    )
                    .await;

                if obj.imp().gallery_generation.get() != gallery_gen
                    || obj.imp().chat.upgrade().is_none_or(|c| c.id() != target_chat_id)
                    || *obj.imp().topic_id.borrow() != topic_id
                {
                    return;
                }

                obj.imp().is_loading_newer.set(false);
                if let Ok(found) = res {
                    let count_before = obj.imp().items.borrow().len();
                    obj.merge_gallery_messages(found.messages, None);
                    if obj.imp().items.borrow().len() == count_before {
                        obj.imp().has_more_newer.set(false);
                    }
                }
            }
        ));
    }

    fn navigate_prev(&self) {
        let imp = self.imp();
        let idx = imp.current_index.get();
        if idx > 0 {
            imp.current_index.set(idx - 1);
            self.show_current_item();
            if idx - 1 <= 2 {
                self.maybe_load_more_older();
            }
        }
    }

    fn navigate_next(&self) {
        let imp = self.imp();
        let len = imp.items.borrow().len();
        let idx = imp.current_index.get();
        if idx + 1 < len {
            imp.current_index.set(idx + 1);
            self.show_current_item();
            if idx + 3 >= len {
                self.maybe_load_more_newer();
            }
        }
    }

    fn update_navigation_ui(&self) {
        let imp = self.imp();
        let len = imp.items.borrow().len();
        let idx = imp.current_index.get();

        let hide_arrows = imp.arrows_hidden_by_swipe.get();
        if let Some(prev_btn) = imp.prev_button.borrow().as_ref() {
            prev_btn.set_visible(!hide_arrows && idx > 0);
        }
        if let Some(next_btn) = imp.next_button.borrow().as_ref() {
            next_btn.set_visible(!hide_arrows && idx + 1 < len);
        }

        let item_opt = imp.items.borrow().get(idx).cloned();
        if let (Some(title), Some(item)) = (imp.window_title.borrow().as_ref(), item_opt) {
            let kind_title = match &item.kind {
                ViewerMediaKind::Photo { .. } => gettext("Photo"),
                ViewerMediaKind::Video {
                    is_animation: true, ..
                } => gettext("GIF"),
                ViewerMediaKind::Video { .. } => gettext("Video"),
            };
            title.set_title(&kind_title);
            let date_str = glib::DateTime::from_unix_utc(item.date as i64)
                .and_then(|dt| dt.to_local())
                .and_then(|dt| dt.format("%x %X"))
                .map(|s| s.to_string())
                .unwrap_or_default();
            if len > 1 {
                if date_str.is_empty() {
                    title.set_subtitle(&format!("{} / {}", idx + 1, len));
                } else {
                    title.set_subtitle(&format!("{} / {} • {}", idx + 1, len, date_str));
                }
            } else {
                title.set_subtitle(&date_str);
            }
        }
    }

    fn show_current_item(&self) {
        let imp = self.imp();
        let item = {
            let items = imp.items.borrow();
            items.get(imp.current_index.get()).cloned()
        };
        let Some(item) = item else {
            return;
        };

        self.clear_media();
        imp.current_local_path.replace(None);
        if let Some(save_btn) = imp.save_button.borrow().as_ref() {
            save_btn.set_sensitive(false);
        }

        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        // Reset zoom to fit when switching media
        imp.fit_to_window.set(true);
        imp.zoom_factor.set(1.0);
        self.apply_zoom();

        // Update caption overlay
        let has_caption = !item.caption_markup.is_empty();
        if let Some(label) = imp.caption_label.borrow().as_ref() {
            label.set_markup(&item.caption_markup);
        }
        if let Some(caption_box) = imp.caption_box.borrow().as_ref() {
            caption_box.set_visible(has_caption);
        }

        self.update_navigation_ui();

        let Some(session) = imp.session.upgrade() else {
            return;
        };

        match item.kind.clone() {
            ViewerMediaKind::Photo {
                file_id,
                minithumbnail,
                local_path,
                ..
            } => {
                if let Some(vc) = imp.video_controls.borrow().as_ref() {
                    vc.set_visible(false);
                }

                if let Some(cached) = texture_cache::get_cached_file(file_id, 0) {
                    if let Some(pic) = imp.picture.borrow().as_ref() {
                        pic.set_paintable(Some(&cached));
                    }
                    if let Some(sp) = imp.spinner.borrow().as_ref() {
                        sp.set_visible(false);
                    }
                    if let Some(path) = local_path {
                        self.mark_file_ready(path);
                    } else {
                        utils::spawn(clone!(
                            #[weak(rename_to = obj)]
                            self,
                            #[weak]
                            session,
                            async move {
                                if let Ok(file) = session.download_file(file_id).await {
                                    if obj.imp().load_generation.get() == gen {
                                        obj.mark_file_ready(file.local.path);
                                    }
                                }
                            }
                        ));
                    }
                    return;
                }

                let minithumb = minithumbnail
                    .as_deref()
                    .and_then(texture_cache::get_or_decode_minithumbnail);
                if let Some(pic) = imp.picture.borrow().as_ref() {
                    pic.set_paintable(minithumb.as_ref());
                }
                if let Some(sp) = imp.spinner.borrow().as_ref() {
                    sp.set_visible(true);
                }

                if let Some(path) = local_path {
                    self.decode_photo_async(file_id, path, gen);
                } else {
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        session,
                        async move {
                            match session.download_file(file_id).await {
                                Ok(file) => {
                                    if obj.imp().load_generation.get() == gen {
                                        obj.decode_photo_async(file_id, file.local.path, gen);
                                    }
                                }
                                Err(e) => {
                                    log::warn!("MediaViewer photo download failed: {e:?}");
                                    if obj.imp().load_generation.get() == gen {
                                        if let Some(sp) = obj.imp().spinner.borrow().as_ref() {
                                            sp.set_visible(false);
                                        }
                                    }
                                }
                            }
                        }
                    ));
                }
            }
            ViewerMediaKind::Video {
                file_id,
                minithumbnail,
                local_path,
                is_animation,
                ..
            } => {
                if let Some(vc) = imp.video_controls.borrow().as_ref() {
                    vc.set_visible(!is_animation);
                }
                let minithumb = minithumbnail
                    .as_deref()
                    .and_then(texture_cache::get_or_decode_minithumbnail);
                if let Some(pic) = imp.picture.borrow().as_ref() {
                    pic.set_paintable(minithumb.as_ref());
                }

                if let Some(path) = local_path {
                    self.attach_video(&path, is_animation);
                } else {
                    if let Some(sp) = imp.spinner.borrow().as_ref() {
                        sp.set_visible(true);
                    }
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        session,
                        async move {
                            match session.download_file(file_id).await {
                                Ok(file) => {
                                    if obj.imp().load_generation.get() == gen {
                                        obj.attach_video(&file.local.path, is_animation);
                                    }
                                }
                                Err(e) => {
                                    log::warn!("MediaViewer video download failed: {e:?}");
                                    if obj.imp().load_generation.get() == gen {
                                        if let Some(sp) = obj.imp().spinner.borrow().as_ref() {
                                            sp.set_visible(false);
                                        }
                                    }
                                }
                            }
                        }
                    ));
                }
            }
        }
    }

    fn decode_photo_async(&self, file_id: i32, path: String, gen: u64) {
        self.mark_file_ready(path.clone());
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let texture = texture_cache::load_file_texture(file_id, path, 0).await;
                let imp = obj.imp();
                if imp.load_generation.get() != gen {
                    return;
                }
                if let Some(sp) = imp.spinner.borrow().as_ref() {
                    sp.set_visible(false);
                }
                if let Some(tex) = texture {
                    if let Some(pic) = imp.picture.borrow().as_ref() {
                        pic.set_paintable(Some(&tex));
                    }
                }
            }
        ));
    }

    fn ensure_player_stream(&self) -> crate::ui::PlayerStream {
        let imp = self.imp();
        if let Some(media) = imp.media_file.borrow().as_ref() {
            return media.clone();
        }

        let media = crate::ui::PlayerStream::new();

        let h_playing = media.connect_playing_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if let Some(btn) = obj.imp().play_pause_button.borrow().as_ref() {
                    btn.set_icon_name(if media.is_playing() {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    });
                }
            }
        ));

        let h_muted = media.connect_muted_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if let Some(btn) = obj.imp().mute_button.borrow().as_ref() {
                    btn.set_icon_name(if media.is_muted() {
                        "audio-volume-muted-symbolic"
                    } else {
                        "audio-volume-high-symbolic"
                    });
                }
            }
        ));

        let h_timestamp = media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if obj.imp().has_active_video.get() {
                    obj.update_video_progress(media);
                }
            }
        ));

        let h_duration = media.connect_duration_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if obj.imp().has_active_video.get() {
                    obj.update_video_progress(media);
                }
            }
        ));

        let h_prepared = media.connect_prepared_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if !imp.has_active_video.get() {
                    return;
                }
                if media.is_prepared() && media.error().is_none() {
                    if let Some(sp) = imp.spinner.borrow().as_ref() {
                        sp.set_visible(false);
                    }
                    if let Some(pic) = imp.picture.borrow().as_ref() {
                        pic.set_paintable(Some(media));
                    }
                }
            }
        ));

        let h_error = media.connect_error_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if !imp.has_active_video.get() {
                    return;
                }
                if let Some(err) = media.error() {
                    log::warn!("MediaViewer video playback error: {err}");
                    if let Some(sp) = imp.spinner.borrow().as_ref() {
                        sp.set_visible(false);
                    }
                }
            }
        ));

        imp.media_handlers.borrow_mut().extend([
            h_playing,
            h_muted,
            h_timestamp,
            h_duration,
            h_prepared,
            h_error,
        ]);
        imp.media_file.replace(Some(media.clone()));
        media
    }

    fn attach_video(&self, path: &str, is_animation: bool) {
        let imp = self.imp();
        self.mark_file_ready(path.to_string());

        let media = self.ensure_player_stream();
        media.set_loop(is_animation);
        media.set_muted(is_animation);
        imp.has_active_video.set(true);
        media.load(path);

        // Keep the thumbnail paintable visible on `picture` while `PlayerStream` prerolls,
        // swapping only once `is_prepared()` is true without errors.
        if media.is_prepared() && media.error().is_none() {
            if let Some(sp) = imp.spinner.borrow().as_ref() {
                sp.set_visible(false);
            }
            if let Some(pic) = imp.picture.borrow().as_ref() {
                pic.set_paintable(Some(&media));
            }
        } else if let Some(sp) = imp.spinner.borrow().as_ref() {
            sp.set_visible(media.error().is_none());
        }
        self.update_video_progress(&media);

        if !is_animation {
            crate::services::media_playback::MediaPlaybackService::global().pause();
            media.play();
        } else if crate::application::autoplay_animations() {
            media.play();
        }
    }

    fn update_video_progress(&self, media: &crate::ui::PlayerStream) {
        let imp = self.imp();
        let duration_us = media.duration();
        let pos_us = media.timestamp();

        if let Some(label) = imp.time_label.borrow().as_ref() {
            let pos_s = (pos_us / 1_000_000).max(0);
            let dur_s = (duration_us / 1_000_000).max(0);
            label.set_label(&format!(
                "{} / {}",
                format_duration(pos_s),
                format_duration(dur_s)
            ));
        }

        if let Some(scale) = imp.seek_scale.borrow().as_ref() {
            let frac = if duration_us > 0 {
                (pos_us as f64 / duration_us as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            imp.updating_scale.set(true);
            scale.set_value(frac);
            imp.updating_scale.set(false);
        }
    }

    fn mark_file_ready(&self, path: String) {
        if path.is_empty() {
            return;
        }
        let imp = self.imp();
        let idx = imp.current_index.get();
        if let Some(item) = imp.items.borrow_mut().get_mut(idx) {
            match &mut item.kind {
                ViewerMediaKind::Photo { local_path, .. }
                | ViewerMediaKind::Video { local_path, .. } => {
                    if local_path.is_none() {
                        *local_path = Some(path.clone());
                    }
                }
            }
        }
        imp.current_local_path.replace(Some(path));
        if let Some(save_btn) = imp.save_button.borrow().as_ref() {
            save_btn.set_sensitive(true);
        }
    }

    fn toggle_video_play_pause(&self) {
        if !self.imp().has_active_video.get() {
            return;
        }
        let media = self.imp().media_file.borrow().clone();
        if let Some(media) = media {
            if media.is_playing() {
                media.pause();
            } else {
                if !media.is_muted() {
                    crate::services::media_playback::MediaPlaybackService::global().pause();
                }
                media.play();
            }
        }
    }

    fn toggle_video_mute(&self) {
        if !self.imp().has_active_video.get() {
            return;
        }
        let media = self.imp().media_file.borrow().clone();
        if let Some(media) = media {
            let new_muted = !media.is_muted();
            if !new_muted && media.is_playing() {
                crate::services::media_playback::MediaPlaybackService::global().pause();
            }
            media.set_muted(new_muted);
        }
    }

    fn zoom_in(&self) {
        let imp = self.imp();
        let next = if imp.fit_to_window.get() {
            1.25
        } else {
            (imp.zoom_factor.get() * 1.25).min(4.0)
        };
        imp.fit_to_window.set(false);
        imp.zoom_factor.set(next);
        self.apply_zoom();
    }

    fn zoom_out(&self) {
        let imp = self.imp();
        let next = if imp.fit_to_window.get() {
            0.75
        } else {
            (imp.zoom_factor.get() / 1.25).max(0.25)
        };
        imp.fit_to_window.set(false);
        imp.zoom_factor.set(next);
        self.apply_zoom();
    }

    fn zoom_fit(&self) {
        let imp = self.imp();
        imp.fit_to_window.set(true);
        imp.zoom_factor.set(1.0);
        self.apply_zoom();
    }

    fn toggle_fit_or_actual(&self) {
        let imp = self.imp();
        if imp.fit_to_window.get() {
            imp.fit_to_window.set(false);
            imp.zoom_factor.set(1.0);
        } else {
            imp.fit_to_window.set(true);
            imp.zoom_factor.set(1.0);
        }
        self.apply_zoom();
    }

    fn apply_zoom(&self) {
        let imp = self.imp();
        let fit = imp.fit_to_window.get();
        let zoom = imp.zoom_factor.get();

        if let Some(btn) = imp.zoom_fit_button.borrow().as_ref() {
            if fit {
                btn.set_label(&gettext("Fit"));
            } else {
                btn.set_label(&format!("{}%", (zoom * 100.0).round() as i32));
            }
        }

        let natural = {
            let items = imp.items.borrow();
            items
                .get(imp.current_index.get())
                .map(|i| i.natural_size())
                .unwrap_or((800, 600))
        };

        if let Some(pic) = imp.picture.borrow().as_ref() {
            if fit {
                pic.set_can_shrink(true);
                pic.set_halign(gtk::Align::Fill);
                pic.set_valign(gtk::Align::Fill);
                pic.set_size_request(-1, -1);
            } else {
                let w = ((natural.0 as f64) * zoom).round().max(64.0) as i32;
                let h = ((natural.1 as f64) * zoom).round().max(64.0) as i32;
                pic.set_can_shrink(false);
                pic.set_halign(gtk::Align::Center);
                pic.set_valign(gtk::Align::Center);
                pic.set_size_request(w, h);
            }
        }
    }

    fn save_as(&self) {
        let imp = self.imp();
        let Some(src_path) = imp.current_local_path.borrow().clone() else {
            return;
        };
        let suggested_name = {
            let items = imp.items.borrow();
            items
                .get(imp.current_index.get())
                .map(|i| i.suggested_filename())
                .unwrap_or_else(|| "media".to_string())
        };

        let dialog = gtk::FileDialog::builder()
            .title(gettext("Save Media"))
            .modal(true)
            .initial_name(&suggested_name)
            .build();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let Ok(dest_file) = dialog.save_future(Some(&obj)).await else {
                    return;
                };
                let Some(dest_path) = dest_file.path() else {
                    return;
                };
                let result =
                    gio::spawn_blocking(move || std::fs::copy(&src_path, &dest_path)).await;
                let toast_title = match result {
                    Ok(Ok(_)) => gettext("Media saved"),
                    Ok(Err(e)) => {
                        log::warn!("Failed to save media: {e:?}");
                        gettext("Failed to save media")
                    }
                    Err(e) => {
                        log::warn!("Save media task failed: {e:?}");
                        gettext("Failed to save media")
                    }
                };
                if let Some(overlay) = obj.imp().toast_overlay.borrow().as_ref() {
                    overlay.add_toast(adw::Toast::new(&toast_title));
                }
            }
        ));
    }
}

fn format_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}
