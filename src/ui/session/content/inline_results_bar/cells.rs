use std::cell::{Cell, OnceCell};

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::glib;

use super::model::{ResultInfo, ResultKind};
use super::InlineResultsBar;
use crate::model as app_model;
use crate::services::texture_cache;
use crate::utils;

/// Edge of a square tile in the media grid.
pub(super) const GRID_TILE_SIZE: i32 = 96;
/// Edge of the square thumbnail in an article row.
pub(super) const LIST_THUMB_SIZE: i32 = 40;
/// Max decoded texture edge for thumbnails (a bit above tile size for HiDPI).
const THUMB_DECODE_SIZE: u32 = 192;

#[derive(Clone, Debug)]
pub(super) struct InlineResultEntry {
    pub(super) inline_query_id: i64,
    pub(super) info: ResultInfo,
}

mod thumb_slot_imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct InlineThumbSlot {
        pub(super) size: Cell<i32>,
        pub(super) generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InlineThumbSlot {
        const NAME: &'static str = "PaplInlineThumbSlot";
        type Type = super::InlineThumbSlot;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for InlineThumbSlot {
        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for InlineThumbSlot {}
    impl BinImpl for InlineThumbSlot {}
}

glib::wrapper! {
    /// Square thumbnail slot with generation-guarded async download/decode cancellation.
    pub(crate) struct InlineThumbSlot(ObjectSubclass<thumb_slot_imp::InlineThumbSlot>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl InlineThumbSlot {
    pub(super) fn new(size: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().size.set(size);
        obj.set_width_request(size);
        obj.set_height_request(size);
        obj.set_overflow(gtk::Overflow::Hidden);
        obj
    }

    pub(super) fn bind(
        &self,
        info: &ResultInfo,
        session: Option<&app_model::ClientStateSession>,
        fit: gtk::ContentFit,
    ) {
        let imp = self.imp();
        let gen = imp.generation.get().wrapping_add(1);
        imp.generation.set(gen);
        let size = imp.size.get();

        if let Some(texture) = info
            .minithumbnail
            .as_deref()
            .and_then(texture_cache::get_or_decode_minithumbnail)
        {
            self.set_child(Some(&make_picture(&texture, size, fit)));
        } else {
            let icon = gtk::Image::builder()
                .icon_name(info.kind.icon_name())
                .pixel_size((size / 3).max(16))
                .css_classes(["dim-label"])
                .build();
            self.set_child(Some(&icon));
        }

        if let (Some(file), Some(session)) = (info.thumb.clone(), session) {
            let file_id = file.id;
            if let Some(cached) = texture_cache::get_cached_file(file_id, THUMB_DECODE_SIZE) {
                self.set_child(Some(&make_picture(&cached, size, fit)));
                return;
            }

            utils::spawn(clone!(
                #[weak(rename_to = slot)]
                self,
                #[weak]
                session,
                async move {
                    let path = if file.local.is_downloading_completed && !file.local.path.is_empty()
                    {
                        file.local.path
                    } else {
                        match session.download_file(file_id).await {
                            Ok(downloaded) if !downloaded.local.path.is_empty() => {
                                downloaded.local.path
                            }
                            Ok(_) => return,
                            Err(e) => {
                                log::debug!(
                                    "Inline result thumbnail download failed (file_id={file_id}): {e:?}"
                                );
                                return;
                            }
                        }
                    };

                    if slot.imp().generation.get() != gen {
                        return;
                    }

                    if let Some(texture) =
                        texture_cache::load_file_texture(file_id, path, THUMB_DECODE_SIZE).await
                    {
                        if slot.imp().generation.get() == gen {
                            slot.set_child(Some(&make_picture(&texture, size, fit)));
                        }
                    }
                }
            ));
        }
    }

    pub(super) fn unbind(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        self.set_child(gtk::Widget::NONE);
    }
}

mod list_row_imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct InlineListRow {
        pub(super) thumb: OnceCell<InlineThumbSlot>,
        pub(super) title_label: OnceCell<gtk::Label>,
        pub(super) subtitle_label: OnceCell<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InlineListRow {
        const NAME: &'static str = "PaplInlineListRow";
        type Type = super::InlineListRow;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for InlineListRow {
        fn constructed(&self) {
            self.parent_constructed();

            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(12)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(10)
                .margin_end(10)
                .build();

            let thumb = InlineThumbSlot::new(LIST_THUMB_SIZE);
            thumb.set_valign(gtk::Align::Center);
            thumb.add_css_class("card");

            let text_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .valign(gtk::Align::Center)
                .hexpand(true)
                .build();

            let title_label = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .single_line_mode(true)
                .build();
            title_label.add_css_class("heading");

            let subtitle_label = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .lines(2)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build();
            subtitle_label.add_css_class("dim-label");
            subtitle_label.add_css_class("caption");

            text_box.append(&title_label);
            text_box.append(&subtitle_label);
            row_box.append(&thumb);
            row_box.append(&text_box);
            self.obj().set_child(Some(&row_box));

            let _ = self.thumb.set(thumb);
            let _ = self.title_label.set(title_label);
            let _ = self.subtitle_label.set(subtitle_label);
        }

        fn dispose(&self) {
            self.obj().unbind();
        }
    }

    impl WidgetImpl for InlineListRow {}
    impl BinImpl for InlineListRow {}
}

glib::wrapper! {
    /// Recycled row widget for the inline results `GtkListView`.
    pub(crate) struct InlineListRow(ObjectSubclass<list_row_imp::InlineListRow>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl InlineListRow {
    pub(super) fn new() -> Self {
        glib::Object::new()
    }

    pub(super) fn bind(&self, info: &ResultInfo, session: Option<&app_model::ClientStateSession>) {
        let imp = self.imp();
        if let Some(title) = imp.title_label.get() {
            title.set_text(&info.title);
        }
        if let Some(subtitle) = imp.subtitle_label.get() {
            subtitle.set_text(&info.subtitle);
            subtitle.set_visible(!info.subtitle.is_empty());
        }
        if let Some(thumb) = imp.thumb.get() {
            thumb.bind(info, session, gtk::ContentFit::Cover);
        }
    }

    pub(super) fn unbind(&self) {
        let imp = self.imp();
        if let Some(thumb) = imp.thumb.get() {
            thumb.unbind();
        }
        if let Some(title) = imp.title_label.get() {
            title.set_text("");
        }
        if let Some(subtitle) = imp.subtitle_label.get() {
            subtitle.set_text("");
            subtitle.set_visible(false);
        }
    }
}

fn make_picture(texture: &gtk::gdk::Texture, size: i32, fit: gtk::ContentFit) -> gtk::Picture {
    let picture = gtk::Picture::new();
    picture.set_paintable(Some(texture));
    picture.set_content_fit(fit);
    picture.set_can_shrink(true);
    picture.set_size_request(size, size);
    picture
}

pub(super) fn build_grid_factory(bar: &InlineResultsBar) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        list_item.set_child(Some(&InlineThumbSlot::new(GRID_TILE_SIZE)));
    });
    factory.connect_bind(clone!(
        #[weak]
        bar,
        move |_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(item) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let Some(tile) = list_item.child().and_downcast::<InlineThumbSlot>() else {
                return;
            };
            let entry = item.borrow::<InlineResultEntry>();
            let info = &entry.info;
            let fit = if info.kind == ResultKind::Sticker {
                gtk::ContentFit::Contain
            } else {
                gtk::ContentFit::Cover
            };
            if info.kind == ResultKind::Sticker {
                tile.remove_css_class("card");
            } else {
                tile.add_css_class("card");
            }
            tile.set_tooltip_text(Some(&info.title));
            let session = bar.session();
            tile.bind(info, session.as_ref(), fit);
        }
    ));
    factory.connect_unbind(|_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(tile) = list_item.child().and_downcast::<InlineThumbSlot>() {
            tile.unbind();
            tile.set_tooltip_text(None);
            tile.remove_css_class("card");
        }
    });
    factory
}

pub(super) fn build_list_factory(bar: &InlineResultsBar) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        list_item.set_child(Some(&InlineListRow::new()));
    });
    factory.connect_bind(clone!(
        #[weak]
        bar,
        move |_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(item) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let Some(row) = list_item.child().and_downcast::<InlineListRow>() else {
                return;
            };
            let entry = item.borrow::<InlineResultEntry>();
            let session = bar.session();
            row.bind(&entry.info, session.as_ref());
        }
    ));
    factory.connect_unbind(|_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(row) = list_item.child().and_downcast::<InlineListRow>() {
            row.unbind();
        }
    });
    factory
}
