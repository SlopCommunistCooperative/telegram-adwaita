use std::collections::HashSet;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::{create_section_label, show_sticker_set_dialog, EmojiStickerPicker};
use crate::ui::components::sticker::Sticker;
use crate::utils;

impl EmojiStickerPicker {
    pub(super) fn build_stickers_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search stickers…"))
            .hexpand(true)
            .build();

        let strip_scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let pack_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        strip_scrolled.set_child(Some(&pack_strip));

        let header = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        let pack_title = create_section_label(&gettext("Stickers"));
        pack_title.set_hexpand(true);
        pack_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let preview_btn = gtk::Button::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("View Sticker Pack"))
            .css_classes(["flat"])
            .visible(false)
            .build();
        preview_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |btn| {
                let set_id = picker.imp().sticker_active_set_id.get();
                if set_id != 0 {
                    if let Some(session) = picker.imp().session.upgrade() {
                        show_sticker_set_dialog(btn, &session, set_id);
                    }
                }
            }
        ));
        header.append(&pack_title);
        header.append(&preview_btn);

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(16)
            .visible(false)
            .build();

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(|_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let widget = Sticker::with_size_static(64);
            widget.set_halign(gtk::Align::Center);
            widget.set_valign(gtk::Align::Center);
            widget.set_margin_top(2);
            widget.set_margin_bottom(2);
            widget.set_margin_start(2);
            widget.set_margin_end(2);
            list_item.set_child(Some(&widget));
        });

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
                let Some(widget) = list_item.child().and_downcast::<Sticker>() else {
                    return;
                };
                let sticker = item.borrow::<tdlib::types::Sticker>().clone();
                if !sticker.emoji.is_empty() {
                    widget.set_tooltip_text(Some(&sticker.emoji));
                } else {
                    widget.set_tooltip_text(None);
                }
                widget.update_sticker(sticker, false, session);
            }
        ));

        factory.connect_unbind(|_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let Some(widget) = list_item.child().and_downcast::<Sticker>() {
                widget.pause_animation();
                widget.set_tooltip_text(None);
            }
        });

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(4)
            .max_columns(5)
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
                    let sticker = item.borrow::<tdlib::types::Sticker>().clone();
                    let cb = picker.imp().on_sticker_picked.borrow().clone();
                    if let Some(cb) = cb {
                        cb(sticker);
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
        container.append(&strip_scrolled);
        container.append(&header);
        container.append(&status_label);
        container.append(&scrolled);

        imp.sticker_search_entry.replace(Some(search_entry.clone()));
        imp.sticker_pack_strip.replace(Some(pack_strip));
        imp.sticker_pack_title.replace(Some(pack_title));
        imp.sticker_pack_preview_btn.replace(Some(preview_btn));
        imp.sticker_status_label.replace(Some(status_label));
        imp.sticker_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.on_sticker_search_changed(entry.text().as_str());
            }
        ));

        container.upcast()
    }

    fn set_sticker_grid_items(
        &self,
        title: &str,
        set_id: i64,
        stickers: &[tdlib::types::Sticker],
        remember_as_active: bool,
    ) {
        let imp = self.imp();
        if remember_as_active {
            imp.sticker_active_set_id.set(set_id);
            imp.sticker_active_title.replace(title.to_string());
            imp.sticker_active_items.replace(stickers.to_vec());
        }
        if let Some(lbl) = imp.sticker_pack_title.borrow().clone() {
            lbl.set_label(title);
        }
        if let Some(btn) = imp.sticker_pack_preview_btn.borrow().clone() {
            btn.set_visible(set_id != 0);
        }
        if let Some(status) = imp.sticker_status_label.borrow().clone() {
            if stickers.is_empty() {
                status.set_label(&gettext("No stickers"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.sticker_store.borrow().clone() {
            let objects: Vec<glib::Object> = stickers
                .iter()
                .cloned()
                .map(|s| glib::BoxedAnyObject::new(s).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn select_sticker_pack(&self, set_id: i64, title: String, covers: Vec<tdlib::types::Sticker>) {
        let imp = self.imp();
        if let Some(entry) = imp.sticker_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        if let Some(cached) = imp.sticker_pack_cache.borrow().get(&set_id).cloned() {
            self.set_sticker_grid_items(&title, set_id, &cached, true);
            return;
        }
        self.set_sticker_grid_items(&title, set_id, &covers, true);
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let gen = imp.sticker_load_gen.get();
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let Ok(set) = session.get_sticker_set(set_id).await else {
                    return;
                };
                if picker.imp().sticker_load_gen.get() != gen {
                    return;
                }
                picker
                    .imp()
                    .sticker_pack_cache
                    .borrow_mut()
                    .insert(set_id, set.stickers.clone());
                if picker.imp().sticker_active_set_id.get() == set_id {
                    picker.set_sticker_grid_items(&title, set_id, &set.stickers, true);
                }
            }
        ));
    }

    pub(super) fn load_stickers_tab(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.stickers_loaded.set(true);
        let gen = imp.sticker_load_gen.get().wrapping_add(1);
        imp.sticker_load_gen.set(gen);

        let pack_strip = imp.sticker_pack_strip.borrow().clone();
        let Some(pack_strip) = pack_strip else {
            return;
        };

        while let Some(child) = pack_strip.first_child() {
            pack_strip.remove(&child);
        }
        imp.sticker_widgets.borrow_mut().clear();
        if let Some(store) = imp.sticker_store.borrow().clone() {
            store.remove_all();
        }
        if let Some(status) = imp.sticker_status_label.borrow().clone() {
            status.set_label(&gettext("Loading stickers…"));
            status.set_visible(true);
        }

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (favorites_res, recent_res, sets_res) = futures::future::join3(
                    session.get_favorite_stickers(),
                    session.get_recent_stickers(false),
                    session.get_installed_sticker_sets(tdlib::enums::StickerType::Regular),
                )
                .await;

                if picker.imp().sticker_load_gen.get() != gen {
                    return;
                }

                let mut selected_initial = false;

                if let Ok(stickers) = favorites_res {
                    if !stickers.is_empty() {
                        if !selected_initial {
                            selected_initial = true;
                            picker.set_sticker_grid_items(
                                &gettext("Favorites"),
                                0,
                                &stickers,
                                true,
                            );
                        }
                        let jump = gtk::Button::builder()
                            .icon_name("starred-symbolic")
                            .tooltip_text(gettext("Favorites"))
                            .css_classes(["flat"])
                            .build();
                        jump.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                if let Some(entry) =
                                    picker.imp().sticker_search_entry.borrow().clone()
                                {
                                    if !entry.text().is_empty() {
                                        entry.set_text("");
                                    }
                                }
                                picker.set_sticker_grid_items(
                                    &gettext("Favorites"),
                                    0,
                                    &stickers,
                                    true,
                                );
                            }
                        ));
                        pack_strip.append(&jump);
                    }
                }

                if let Ok(stickers) = recent_res {
                    if !stickers.is_empty() {
                        if !selected_initial {
                            selected_initial = true;
                            picker.set_sticker_grid_items(&gettext("Recent"), 0, &stickers, true);
                        }
                        let jump = gtk::Button::builder()
                            .icon_name("document-open-recent-symbolic")
                            .tooltip_text(gettext("Recent"))
                            .css_classes(["flat"])
                            .build();
                        jump.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                if let Some(entry) =
                                    picker.imp().sticker_search_entry.borrow().clone()
                                {
                                    if !entry.text().is_empty() {
                                        entry.set_text("");
                                    }
                                }
                                picker.set_sticker_grid_items(
                                    &gettext("Recent"),
                                    0,
                                    &stickers,
                                    true,
                                );
                            }
                        ));
                        pack_strip.append(&jump);
                    }
                }

                let mut seen_set_ids = HashSet::new();
                if let Ok(sets) = sets_res {
                    for set_info in sets {
                        seen_set_ids.insert(set_info.id);
                        let set_id = set_info.id;
                        let set_title = set_info.title.clone();
                        let covers = set_info.covers;

                        let strip_btn = if let Some(cover) = covers.first() {
                            let thumb = Sticker::with_size_static(24);
                            thumb.update_sticker(cover.clone(), false, session.clone());
                            picker.imp().sticker_widgets.borrow_mut().push(thumb.downgrade());
                            gtk::Button::builder()
                                .child(&thumb)
                                .tooltip_text(&set_title)
                                .css_classes(["flat"])
                                .build()
                        } else {
                            gtk::Button::builder()
                                .label(
                                    set_title
                                        .chars()
                                        .next()
                                        .map(|c| c.to_string())
                                        .unwrap_or_else(|| "S".to_string()),
                                )
                                .tooltip_text(&set_title)
                                .css_classes(["flat"])
                                .build()
                        };

                        if !selected_initial {
                            selected_initial = true;
                            picker.select_sticker_pack(set_id, set_title.clone(), covers.clone());
                        }

                        strip_btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.select_sticker_pack(
                                    set_id,
                                    set_title.clone(),
                                    covers.clone(),
                                );
                            }
                        ));
                        pack_strip.append(&strip_btn);
                    }

                    // Preserve cached packs for sets that are still installed; prune removed ones.
                    picker
                        .imp()
                        .sticker_pack_cache
                        .borrow_mut()
                        .retain(|id, _| seen_set_ids.contains(id));
                }

                if !selected_initial {
                    picker.set_sticker_grid_items(&gettext("Stickers"), 0, &[], true);
                }
            }
        ));
    }

    fn on_sticker_search_changed(&self, raw_query: &str) {
        let imp = self.imp();
        if let Some(id) = imp.sticker_search_timer.take() {
            id.remove();
        }

        let query = raw_query.trim().to_string();
        let gen = imp.sticker_search_gen.get().wrapping_add(1);
        imp.sticker_search_gen.set(gen);

        if query.is_empty() {
            let title = imp.sticker_active_title.borrow().clone();
            let set_id = imp.sticker_active_set_id.get();
            let items = imp.sticker_active_items.borrow().clone();
            self.set_sticker_grid_items(&title, set_id, &items, false);
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(200),
            clone!(
                #[weak(rename_to = picker)]
                self,
                move || {
                    picker.imp().sticker_search_timer.take();
                    picker.run_sticker_search(query, gen);
                }
            ),
        );
        imp.sticker_search_timer.replace(Some(timer_id));
    }

    fn run_sticker_search(&self, query: String, gen: u64) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let Ok(stickers) = session
                    .search_stickers(tdlib::enums::StickerType::Regular, query.clone(), query, 0, 48)
                    .await
                else {
                    return;
                };

                if picker.imp().sticker_search_gen.get() != gen {
                    return;
                }

                picker.set_sticker_grid_items(&gettext("Search Results"), 0, &stickers, false);
            }
        ));
    }
}
