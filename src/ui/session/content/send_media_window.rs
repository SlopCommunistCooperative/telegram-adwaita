use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::path::Path;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::utils;

const PREVIEW_MAX_SIZE: u32 = 1280;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    Photo,
    Video,
    Audio,
    #[default]
    Document,
}

impl MediaKind {
    fn from_mime(mime: &str) -> Self {
        match mime {
            "image/jpeg" | "image/jpg" | "image/png" | "image/webp" => Self::Photo,
            m if m.starts_with("video/") => Self::Video,
            m if m.starts_with("audio/") => Self::Audio,
            _ => Self::Document,
        }
    }

    fn window_title(self) -> String {
        match self {
            Self::Photo => gettext("Send Image"),
            Self::Video => gettext("Send Video"),
            Self::Audio => gettext("Send Audio"),
            Self::Document => gettext("Send File"),
        }
    }

    fn fallback_icon_name(self) -> &'static str {
        match self {
            Self::Photo => "image-x-generic-symbolic",
            Self::Video => "video-x-generic-symbolic",
            Self::Audio => "audio-x-generic-symbolic",
            Self::Document => "text-x-generic-symbolic",
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/send_media_window.ui")]
    pub(crate) struct SendMediaWindow {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) path: OnceCell<String>,
        pub(super) reply_to: OnceCell<i64>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) media_kind: Cell<MediaKind>,
        pub(super) image_dimensions: Cell<(i32, i32)>,
        pub(super) emoji_chooser: RefCell<Option<gtk::EmojiChooser>>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) preview_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) file_icon: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) file_name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) file_size_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) caption_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) send_button_stack: TemplateChild<gtk::Stack>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SendMediaWindow {
        const NAME: &'static str = "PaplSendMediaWindow";
        type Type = super::SendMediaWindow;
        type ParentType = adw::Window;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action_async(
                "send-media-window.send-message",
                None,
                |widget, _, _| async move {
                    widget.send_message(false).await;
                },
            );
            klass.install_action_async(
                "send-media-window.send-as-file",
                None,
                |widget, _, _| async move {
                    widget.send_message(true).await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for SendMediaWindow {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.caption_entry
                .connect_activate(clone!(#[weak] obj, move |_| {
                    obj.activate_action("send-media-window.send-message", None).unwrap()
                }));

            self.caption_entry
                .connect_emoji_button_press(clone!(#[weak] obj, move |_, button| {
                    obj.show_emoji_chooser(&button);
                }));
        }

        fn dispose(&self) {
            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for SendMediaWindow {}
    impl WindowImpl for SendMediaWindow {}
    impl AdwWindowImpl for SendMediaWindow {}

    #[gtk::template_callbacks]
    impl SendMediaWindow {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            if key == gdk::Key::Escape
                || (key == gdk::Key::w && modifier == gdk::ModifierType::CONTROL_MASK)
            {
                self.obj().close();
            }

            glib::Propagation::Proceed
        }
    }
}

glib::wrapper! {
    pub(crate) struct SendMediaWindow(ObjectSubclass<imp::SendMediaWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl SendMediaWindow {
    pub(crate) fn new(
        parent: &gtk::Window,
        chat: &model::Chat,
        path: String,
        reply_to: i64,
    ) -> Self {
        let obj: Self = glib::Object::builder()
            .property("transient-for", parent)
            .build();
        let imp = obj.imp();

        imp.caption_entry.set_chat(Some(chat.clone()));
        imp.chat.set(Some(chat));
        imp.path.set(path.clone()).unwrap();
        imp.reply_to.set(reply_to).unwrap();

        obj.setup_file_preview(path);

        obj
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        self.imp().topic_id.replace(topic_id);
    }

    fn setup_file_preview(&self, path: String) {
        let imp = self.imp();

        let fallback_name = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let (guessed_ct, _) = gio::content_type_guess(Some(&path), None);
        let guessed_mime = gio::content_type_get_mime_type(&guessed_ct)
            .map(|s| s.to_string())
            .unwrap_or_default();
        let initial_kind = MediaKind::from_mime(&guessed_mime);

        imp.media_kind.set(initial_kind);
        self.set_title(Some(&initial_kind.window_title()));
        imp.file_name_label.set_text(&fallback_name);
        imp.file_icon
            .set_icon_name(Some(initial_kind.fallback_icon_name()));

        if initial_kind == MediaKind::Photo {
            imp.preview_stack.set_visible_child_name("photo");
            imp.send_button_stack.set_visible_child_name("split");
        } else {
            imp.preview_stack.set_visible_child_name("file");
            imp.send_button_stack.set_visible_child_name(
                if initial_kind == MediaKind::Document {
                    "plain"
                } else {
                    "split"
                },
            );
        }
        self.action_set_enabled(
            "send-media-window.send-as-file",
            initial_kind != MediaKind::Document,
        );

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let gfile = gio::File::for_path(&path);
                let info = gfile
                    .query_info_future(
                        "standard::size,standard::content-type,standard::display-name,standard::symbolic-icon",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT,
                    )
                    .await
                    .ok();

                let imp = obj.imp();
                let mut kind = initial_kind;

                if let Some(info) = info {
                    let display_name = info.display_name();
                    if !display_name.is_empty() {
                        imp.file_name_label.set_text(&display_name);
                    }

                    let size = info.size();
                    if size >= 0 {
                        imp.file_size_label
                            .set_text(&glib::format_size(size as u64));
                    }

                    if let Some(ct) = info.content_type() {
                        let mime = gio::content_type_get_mime_type(&ct)
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        kind = MediaKind::from_mime(&mime);
                        imp.media_kind.set(kind);
                        obj.set_title(Some(&kind.window_title()));
                    }

                    if let Some(icon) = info.symbolic_icon() {
                        imp.file_icon.set_from_gicon(&icon);
                    } else {
                        imp.file_icon
                            .set_icon_name(Some(kind.fallback_icon_name()));
                    }
                }

                obj.action_set_enabled(
                    "send-media-window.send-as-file",
                    kind != MediaKind::Document,
                );
                imp.send_button_stack.set_visible_child_name(
                    if kind == MediaKind::Document {
                        "plain"
                    } else {
                        "split"
                    },
                );

                if kind == MediaKind::Photo {
                    imp.preview_stack.set_visible_child_name("photo");
                    let path_for_decode = path.clone();
                    let decoded = gio::spawn_blocking(move || {
                        let dims = image::image_dimensions(&path_for_decode).ok();
                        let tex =
                            utils::decode_image_from_path_scaled(&path_for_decode, PREVIEW_MAX_SIZE);
                        tex.map(|t| {
                            let (w, h) = dims
                                .map(|(w, h)| (w as i32, h as i32))
                                .unwrap_or_else(|| (t.width(), t.height()));
                            (t, w, h)
                        })
                    })
                    .await;

                    match decoded {
                        Ok(Ok((texture, width, height))) => {
                            let imp = obj.imp();
                            imp.image_dimensions.set((width, height));
                            imp.picture.set_paintable(Some(&texture));
                        }
                        Ok(Err(e)) => {
                            log::warn!("Failed to decode preview image, falling back to file card: {e}");
                            let imp = obj.imp();
                            imp.media_kind.set(MediaKind::Document);
                            obj.set_title(Some(&MediaKind::Document.window_title()));
                            imp.preview_stack.set_visible_child_name("file");
                            imp.send_button_stack.set_visible_child_name("plain");
                            obj.action_set_enabled("send-media-window.send-as-file", false);
                        }
                        Err(e) => {
                            log::warn!("Image decode task failed: {e:?}");
                        }
                    }
                } else {
                    imp.preview_stack.set_visible_child_name("file");
                }
            }
        ));
    }

    fn show_emoji_chooser(&self, parent: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let mut emoji_chooser = imp.emoji_chooser.borrow_mut();
        if emoji_chooser.is_none() {
            let chooser = gtk::EmojiChooser::new();
            chooser.set_parent(parent);
            chooser.connect_emoji_picked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, emoji| {
                    obj.imp().caption_entry.insert_at_cursor(emoji);
                }
            ));
            chooser.connect_hide(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().caption_entry.grab_focus();
                }
            ));
            *emoji_chooser = Some(chooser);
        }
        emoji_chooser.as_ref().unwrap().popup();
    }

    async fn send_message(&self, send_as_file: bool) {
        use tdlib::enums::*;
        use tdlib::types::*;

        let imp = self.imp();

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        self.action_set_enabled("send-media-window.send-message", false);
        self.action_set_enabled("send-media-window.send-as-file", false);

        let path = imp.path.get().unwrap().clone();
        let caption = imp.caption_entry.as_markdown().await;
        let file = InputFile::Local(InputFileLocal { path });

        let kind = imp.media_kind.get();
        let content = if send_as_file || kind == MediaKind::Document {
            InputMessageContent::InputMessageDocument(InputMessageDocument {
                document: file,
                thumbnail: None,
                disable_content_type_detection: send_as_file,
                caption,
            })
        } else {
            match kind {
                MediaKind::Photo => {
                    let (width, height) = imp.image_dimensions.get();
                    InputMessageContent::InputMessagePhoto(InputMessagePhoto {
                        photo: file,
                        thumbnail: None,
                        added_sticker_file_ids: vec![],
                        width,
                        height,
                        caption,
                        show_caption_above_media: false,
                        self_destruct_type: None,
                        has_spoiler: false,
                    })
                }
                MediaKind::Video => InputMessageContent::InputMessageVideo(InputMessageVideo {
                    video: file,
                    thumbnail: None,
                    cover: None,
                    start_timestamp: 0,
                    added_sticker_file_ids: vec![],
                    duration: 0,
                    width: 0,
                    height: 0,
                    supports_streaming: true,
                    caption,
                    show_caption_above_media: false,
                    self_destruct_type: None,
                    has_spoiler: false,
                }),
                MediaKind::Audio => InputMessageContent::InputMessageAudio(InputMessageAudio {
                    audio: file,
                    album_cover_thumbnail: None,
                    duration: 0,
                    title: String::new(),
                    performer: String::new(),
                    caption,
                }),
                MediaKind::Document => unreachable!(),
            }
        };

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        let topic_id = imp.topic_id.borrow().clone();

        let reply_to_id = *imp.reply_to.get().unwrap();
        let reply_to = (reply_to_id != 0).then_some(InputMessageReplyTo::Message(
            InputMessageReplyToMessage {
                message_id: reply_to_id,
                quote: None,
                checklist_task_id: 0,
            },
        ));

        match tdlib::functions::send_message(chat_id, topic_id, reply_to, None, content, client_id)
            .await
        {
            Ok(_) => self.close(),
            Err(e) => {
                self.action_set_enabled("send-media-window.send-message", true);
                self.action_set_enabled(
                    "send-media-window.send-as-file",
                    kind != MediaKind::Document,
                );
                imp.toast_overlay.add_toast(
                    adw::Toast::builder()
                        .title(e.message)
                        .timeout(3)
                        .priority(adw::ToastPriority::High)
                        .build(),
                );
            }
        }
    }
}
