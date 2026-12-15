use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::cells::GifGridCell;
use super::{EmojiStickerPicker, GifPreviewHandle};
use crate::utils;

impl EmojiStickerPicker {
    pub(super) fn clear_active_gif_preview(&self) {
        let imp = self.imp();
        imp.gif_hover_gen
            .set(imp.gif_hover_gen.get().wrapping_add(1));
        if let Some(abort) = imp.gif_hover_abort.take() {
            abort.abort();
        }
        if let Some(mut handle) = imp.active_gif_preview.take() {
            if let Some(id) = handle.prepared_handler.take() {
                handle.media.disconnect(id);
            }
            if let Some(id) = handle.error_handler.take() {
                handle.media.disconnect(id);
            }
            handle.media.pause();
            handle.media.unload();
            if let Some(cell) = handle.cell.upgrade() {
                cell.restore_static_paintable();
            }
        }
    }

    pub(super) fn start_gif_hover_preview(&self, cell: &GifGridCell, path: &str) {
        self.clear_active_gif_preview();

        let media = crate::ui::PlayerStream::new();
        media.set_muted(true);
        media.set_loop(true);

        // Keep the static thumbnail visible on `picture` while `PlayerStream` prerolls,
        // swapping only once `is_prepared()` becomes true without errors.
        let prepared_handler = media.connect_prepared_notify(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            cell,
            move |media| {
                if !media.is_prepared() || media.error().is_some() {
                    return;
                }
                let is_current = picker
                    .imp()
                    .active_gif_preview
                    .borrow()
                    .as_ref()
                    .is_some_and(|h| h.media == *media);
                if is_current && picker.is_mapped() {
                    cell.set_stream_paintable(media);
                }
            }
        ));

        let error_handler = media.connect_error_notify(clone!(
            #[weak(rename_to = picker)]
            self,
            move |media| {
                if media.error().is_some() {
                    let is_current = picker
                        .imp()
                        .active_gif_preview
                        .borrow()
                        .as_ref()
                        .is_some_and(|h| h.media == *media);
                    if is_current {
                        picker.clear_active_gif_preview();
                    }
                }
            }
        ));

        self.imp()
            .active_gif_preview
            .replace(Some(GifPreviewHandle {
                media: media.clone(),
                cell: cell.downgrade(),
                prepared_handler: Some(prepared_handler),
                error_handler: Some(error_handler),
            }));

        media.load(path);
        media.play();

        if media.is_prepared() && media.error().is_none() {
            cell.set_stream_paintable(&media);
        }
    }

    pub(super) fn build_gifs_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(6)
            .margin_start(6)
            .margin_end(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Filter saved GIFs…"))
            .hexpand(true)
            .build();

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(16)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                list_item.set_child(Some(&GifGridCell::new(&picker)));
            }
        ));

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(session) = picker.imp().session.upgrade() else {
                    return;
                };
                let Some(item) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                    return;
                };
                let Some(cell) = list_item.child().and_downcast::<GifGridCell>() else {
                    return;
                };
                let animation = item.borrow::<tdlib::types::Animation>().clone();
                cell.bind(animation, &session);
            }
        ));

        factory.connect_unbind(|_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let Some(cell) = list_item.child().and_downcast::<GifGridCell>() {
                cell.unbind();
            }
        });

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(2)
            .max_columns(3)
            .single_click_activate(true)
            .build();
        grid.add_css_class("navigation-sidebar");

        grid.connect_activate(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            store,
            move |_, pos| {
                if let Some(item) = store.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                    let animation = item.borrow::<tdlib::types::Animation>().clone();
                    let cb = picker.imp().on_animation_picked.borrow().clone();
                    if let Some(cb) = cb {
                        cb(animation);
                    }
                    picker.popdown();
                }
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&grid)
            .build();

        container.append(&search_entry);
        container.append(&status_label);
        container.append(&scrolled);

        imp.gif_search_entry.replace(Some(search_entry.clone()));
        imp.gif_status_label.replace(Some(status_label));
        imp.gif_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.rebuild_gifs_grid(entry.text().as_str());
            }
        ));

        container.upcast()
    }

    pub(super) fn load_gifs_tab(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.gifs_loaded.set(true);
        let gen = imp.gif_load_gen.get().wrapping_add(1);
        imp.gif_load_gen.set(gen);

        if let Some(status) = imp.gif_status_label.borrow().clone() {
            status.set_label(&gettext("Loading GIFs…"));
            status.set_visible(true);
        }

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let res = session.get_saved_animations().await;
                if picker.imp().gif_load_gen.get() != gen {
                    return;
                }

                match res {
                    Ok(animations) => {
                        picker.imp().saved_animations.replace(animations);
                        let filter = picker
                            .imp()
                            .gif_search_entry
                            .borrow()
                            .as_ref()
                            .map(|e| e.text().to_string())
                            .unwrap_or_default();
                        picker.rebuild_gifs_grid(&filter);
                    }
                    Err(e) => {
                        log::warn!("Failed to load saved animations: {e:?}");
                        if let Some(status) = picker.imp().gif_status_label.borrow().clone() {
                            status.set_label(&gettext("Failed to load GIFs"));
                            status.set_visible(true);
                        }
                    }
                }
            }
        ));
    }

    fn rebuild_gifs_grid(&self, raw_filter: &str) {
        let imp = self.imp();
        let gif_store = imp.gif_store.borrow().clone();
        let status_label = imp.gif_status_label.borrow().clone();
        let Some(gif_store) = gif_store else {
            return;
        };

        self.clear_active_gif_preview();

        let filter = raw_filter.trim().to_lowercase();
        let objects: Vec<glib::Object> = {
            let stored = imp.saved_animations.borrow();
            stored
                .iter()
                .filter(|a| {
                    filter.is_empty()
                        || a.file_name.to_lowercase().contains(&filter)
                        || a.mime_type.to_lowercase().contains(&filter)
                })
                .cloned()
                .map(|a| glib::BoxedAnyObject::new(a).upcast())
                .collect()
        };

        if let Some(status) = status_label {
            if objects.is_empty() {
                status.set_label(&if filter.is_empty() {
                    gettext("No saved GIFs")
                } else {
                    gettext("No matching GIFs")
                });
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }

        gif_store.splice(0, gif_store.n_items(), &objects);
    }
}
