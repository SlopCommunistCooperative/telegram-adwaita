mod file_status;
mod status_indicator;

use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use file_status::FileStatus;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::status_indicator::StatusIndicator;
use crate::model;
use crate::services::texture_cache;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

const DOCUMENT_THUMB_MAX_SIZE: u32 = 160;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/document/mod.ui")]
    pub(crate) struct MessageDocument {
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) status_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) active_file_id: Cell<i32>,
        pub(super) download_generation: Cell<u64>,
        pub(super) thumb_generation: Cell<u64>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) file_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) click: TemplateChild<gtk::GestureClick>,
        #[template_child]
        pub(super) file_thumbnail_picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) status_indicator: TemplateChild<ui::MessageDocumentStatusIndicator>,
        #[template_child]
        pub(super) file_name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) file_size_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageDocument {
        const NAME: &'static str = "PaplMessageDocument";
        type Type = super::MessageDocument;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageDocument {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<glib::Object>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for MessageDocument {}
    impl ui::MessageBaseImpl for MessageDocument {}
}

glib::wrapper! {
    pub(crate) struct MessageDocument(ObjectSubclass<imp::MessageDocument>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageDocument {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.handler_id.take()) {
            old.disconnect(handler_id);
        }
        if let Some(handler_id) = imp.status_handler_id.take() {
            imp.click.disconnect(handler_id);
        }
        imp.download_generation
            .set(imp.download_generation.get().wrapping_add(1));

        let mut bindings = imp.bindings.borrow_mut();

        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        imp.message_bubble.update_from_message(message, false);

        let handler_id =
            message.connect_content_notify(clone!(#[weak(rename_to = obj)] self, move |message| {
                obj.update_document(message);
            }));
        imp.handler_id.replace(Some(handler_id));
        self.update_document(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageDocument {
    /// Disconnects signal handlers, watches, and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) = (imp.message.upgrade(), imp.handler_id.take()) {
            old.disconnect(handler_id);
        }
        if let Some(handler_id) = imp.status_handler_id.take() {
            imp.click.disconnect(handler_id);
        }
        imp.download_generation
            .set(imp.download_generation.get().wrapping_add(1));
        imp.thumb_generation
            .set(imp.thumb_generation.get().wrapping_add(1));
        imp.active_file_id.set(0);
        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }
        imp.message.set(None);
        imp.message_bubble.unbind();
    }

    fn update_document(&self, message: &model::Message) {
        if let tdlib::enums::MessageContent::MessageDocument(data) = message.content().0 {
            let imp = self.imp();

            imp.message_bubble.set_label(message.formatted_markup());

            imp.file_name_label.set_label(&data.document.file_name);

            let file_id = data.document.document.id;
            if imp.active_file_id.replace(file_id) != file_id {
                imp.download_generation
                    .set(imp.download_generation.get().wrapping_add(1));
            }

            let session = message.chat_().session_();

            self.try_load_thumbnail(message);
            self.update_status(data.document.document, session);
        }
    }

    fn update_status(
        &self,
        file: tdlib::types::File,
        session: model::ClientStateSession,
    ) -> FileStatus {
        let status = FileStatus::from(&file);

        let size = file.size.max(file.expected_size) as u64;

        self.update_size_label(status, size);
        self.update_button(file, session, status);

        status
    }

    fn update_button(
        &self,
        file: tdlib::types::File,
        session: model::ClientStateSession,
        status: FileStatus,
    ) {
        let imp = self.imp();
        let click = &*imp.click;
        let file_id = file.id;

        imp.status_indicator.set_visible(true);
        imp.status_indicator.set_status(status);
        let gen = imp.download_generation.get();
        let handler_id = match status {
            FileStatus::Uploading(_) => {
                if let Some(handler_id) = imp.status_handler_id.take() {
                    click.disconnect(handler_id);
                }
                return;
            }
            FileStatus::Downloading(_) => click.connect_released(clone!(
                #[weak]
                session,
                move |_, _, _, _| {
                    session.cancel_download_file(file_id);
                }
            )),
            FileStatus::CanBeDownloaded => {
                // Download file
                click.connect_released(clone!(#[weak(rename_to = obj)] self, #[weak] session, move |click, _, _, _| {
                    let imp = obj.imp();
                    if imp.download_generation.get() != gen || imp.active_file_id.get() != file_id {
                        return;
                    }
                    // TODO: Fix bug mentioned here
                    // https://github.com/paper-plane-developers/paper-plane/pull/372#discussion_r968841370
                    session.download_file_with_updates(file_id, clone!(#[weak] obj, #[weak] session, move |file| {
                        let imp = obj.imp();
                        if imp.download_generation.get() != gen
                            || imp.active_file_id.get() != file_id
                            || file.id != file_id
                        {
                            return;
                        }
                        obj.update_status(file, session);
                    }));

                    imp.status_indicator.set_status(FileStatus::Downloading(0.0));
                    let handler_id = click.connect_released(clone!(#[weak] session, move |_, _, _, _| {
                        session.cancel_download_file(file_id);
                    }));
                    if let Some(handler_id) = imp.status_handler_id.replace(Some(handler_id)) {
                        click.disconnect(handler_id);
                    }
                }))
            }
            FileStatus::Downloaded => {
                // Open file
                if imp.file_thumbnail_picture.file().is_some() {
                    imp.status_indicator.set_visible(false);
                }
                let gio_file = gio::File::for_path(&file.local.path);
                click.connect_released(move |_, _, _, _| {
                    if let Err(err) = gio::AppInfo::launch_default_for_uri(
                        &gio_file.uri(),
                        gio::AppLaunchContext::NONE,
                    ) {
                        log::error!("Error: {}", err);
                    }
                })
            }
        };

        if let Some(handler_id) = imp.status_handler_id.replace(Some(handler_id)) {
            click.disconnect(handler_id);
        }
    }

    fn update_size_label(&self, status: FileStatus, size: u64) {
        let size_label = &self.imp().file_size_label;

        match status {
            FileStatus::Downloading(progress) | FileStatus::Uploading(progress) => {
                let downloaded = glib::format_size((size as f64 * progress) as u64);
                let full_size = glib::format_size(size);

                size_label.set_label(&format!("{downloaded} / {full_size}"));
            }
            FileStatus::CanBeDownloaded | FileStatus::Downloaded => {
                size_label.set_label(&glib::format_size(size));
            }
        }
    }

    fn try_load_thumbnail(&self, message: &model::Message) {
        if let tdlib::enums::MessageContent::MessageDocument(data) = message.content().0 {
            let imp = self.imp();
            let gen = imp.thumb_generation.get().wrapping_add(1);
            imp.thumb_generation.set(gen);

            if let Some(thumbnail) = data.document.thumbnail {
                imp.status_indicator.set_masked(false);
                imp.file_thumbnail_picture.set_visible(true);
                imp.file_box.add_css_class("with-thumbnail");

                let file_id = thumbnail.file.id;
                if let Some(texture) =
                    texture_cache::get_cached_file(file_id, DOCUMENT_THUMB_MAX_SIZE)
                {
                    imp.file_thumbnail_picture.set_paintable(Some(&texture));
                    return;
                }

                let minithumb = data
                    .document
                    .minithumbnail
                    .as_ref()
                    .and_then(|m| texture_cache::get_or_decode_minithumbnail(&m.data));
                imp.file_thumbnail_picture.set_paintable(minithumb.as_ref());

                if thumbnail.file.local.is_downloading_completed
                    && !thumbnail.file.local.path.is_empty()
                {
                    let path = thumbnail.file.local.path;
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            if let Some(texture) = texture_cache::load_file_texture(
                                file_id,
                                path,
                                DOCUMENT_THUMB_MAX_SIZE,
                            )
                            .await
                            {
                                if obj.imp().thumb_generation.get() == gen {
                                    obj.imp()
                                        .file_thumbnail_picture
                                        .set_paintable(Some(&texture));
                                }
                            }
                        }
                    ));
                } else {
                    let session = message.chat_().session_();
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        session,
                        async move {
                            if let Ok(file) = session.download_file(file_id).await {
                                if obj.imp().thumb_generation.get() != gen {
                                    return;
                                }
                                if let Some(texture) = texture_cache::load_file_texture(
                                    file_id,
                                    file.local.path,
                                    DOCUMENT_THUMB_MAX_SIZE,
                                )
                                .await
                                {
                                    if obj.imp().thumb_generation.get() == gen {
                                        obj.imp()
                                            .file_thumbnail_picture
                                            .set_paintable(Some(&texture));
                                    }
                                }
                            }
                        }
                    ));
                }
            } else {
                imp.status_indicator.set_masked(true);
                imp.file_thumbnail_picture.set_visible(false);
                imp.file_box.remove_css_class("with-thumbnail");
                imp.file_thumbnail_picture
                    .set_paintable(gdk::Paintable::NONE);
            }
        }
    }
}
