use std::collections::{HashMap, HashSet};

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::emoji_catalog::build_horizontal_strip_scrolled;
use super::{show_sticker_set_dialog, EmojiStickerPicker, StickerListRowData, StripEntry};
use crate::ui::components::custom_emoji::CustomEmojiIcon;
use crate::ui::components::sticker::Sticker;
use crate::utils;

const STICKER_COLUMNS: usize = 5;

impl EmojiStickerPicker {
    pub(super) fn build_stickers_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(4)
            .margin_start(6)
            .margin_end(6)
            .build();

        // 1. Top horizontal pack strip with ZERO overlapping scrollbar slider (#9 fix!)
        let pack_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        let strip_scrolled = build_horizontal_strip_scrolled(&pack_strip);

        // 2. Pill search bar with inline Telegram getEmojiCategories(RegularStickers) mood filters
        let search_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["picker-search-bar"])
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search stickers…"))
            .hexpand(true)
            .css_classes(["picker-search-entry"])
            .build();

        let mood_bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(0)
            .valign(gtk::Align::Center)
            .build();

        search_row.append(&search_entry);
        search_row.append(&mood_bar);

        let status_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .margin_top(24)
            .visible(false)
            .build();

        // 3. Virtualized sectioned GtkListView (Pack Headers + 5-column Sticker rows)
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
                list_item.set_activatable(false);
                list_item.set_selectable(false);
                list_item.set_focusable(false);

                let row_root = gtk::Box::new(gtk::Orientation::Vertical, 0);

                let header_box = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .spacing(4)
                    .margin_top(8)
                    .margin_bottom(4)
                    .margin_start(4)
                    .visible(false)
                    .build();
                let header_label = gtk::Label::builder()
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["picker-section-header"])
                    .build();
                let view_pack_btn = gtk::Button::builder()
                    .icon_name("view-more-symbolic")
                    .tooltip_text(gettext("View Sticker Pack"))
                    .focus_on_click(false)
                    .css_classes(["flat", "circular"])
                    .visible(false)
                    .build();
                let picker_for_pack = picker.downgrade();
                let list_item_for_pack = list_item.downgrade();
                view_pack_btn.connect_clicked(move |btn| {
                    let Some(picker) = picker_for_pack.upgrade() else {
                        return;
                    };
                    let set_id = list_item_for_pack
                        .upgrade()
                        .and_then(|li| li.item())
                        .and_downcast::<glib::BoxedAnyObject>()
                        .map(|obj| match &*obj.borrow::<StickerListRowData>() {
                            StickerListRowData::Header { set_id, .. } => *set_id,
                            StickerListRowData::Items(_) => 0,
                        })
                        .unwrap_or(0);
                    if set_id != 0 {
                        if let Some(session) = picker.imp().session.upgrade() {
                            show_sticker_set_dialog(btn, &session, set_id);
                        }
                    }
                });
                header_box.append(&header_label);
                header_box.append(&view_pack_btn);

                let cells_box = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .homogeneous(true)
                    .spacing(2)
                    .visible(false)
                    .build();

                for col_idx in 0..STICKER_COLUMNS {
                    let sticker_widget = Sticker::with_size_static(62);
                    sticker_widget.set_halign(gtk::Align::Center);
                    sticker_widget.set_valign(gtk::Align::Center);
                    let btn = gtk::Button::builder()
                        .child(&sticker_widget)
                        .focus_on_click(false)
                        .css_classes(["flat", "picker-sticker-cell"])
                        .visible(false)
                        .build();
                    let picker_weak = picker.downgrade();
                    let list_item_weak = list_item.downgrade();
                    btn.connect_clicked(move |_| {
                        let Some(picker) = picker_weak.upgrade() else {
                            return;
                        };
                        let Some(obj) = list_item_weak
                            .upgrade()
                            .and_then(|li| li.item())
                            .and_downcast::<glib::BoxedAnyObject>()
                        else {
                            return;
                        };
                        let sticker = match &*obj.borrow::<StickerListRowData>() {
                            StickerListRowData::Items(items) => items.get(col_idx).cloned(),
                            StickerListRowData::Header { .. } => None,
                        };
                        let Some(sticker) = sticker else {
                            return;
                        };
                        if let Some(cb) = picker.imp().on_sticker_picked.borrow().clone() {
                            cb(sticker);
                        }
                        picker.popdown();
                    });
                    cells_box.append(&btn);
                }

                row_root.append(&header_box);
                row_root.append(&cells_box);
                list_item.set_child(Some(&row_root));
            }
        ));

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(obj) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                    return;
                };
                let Some(row_root) = list_item.child().and_downcast::<gtk::Box>() else {
                    return;
                };
                let Some(header_box) = row_root.first_child().and_downcast::<gtk::Box>() else {
                    return;
                };
                let Some(cells_box) = row_root.last_child().and_downcast::<gtk::Box>() else {
                    return;
                };

                let row_data = obj.borrow::<StickerListRowData>().clone();
                match row_data {
                    StickerListRowData::Header { title, set_id } => {
                        cells_box.set_visible(false);
                        if let Some(lbl) = header_box.first_child().and_downcast::<gtk::Label>() {
                            lbl.set_label(&title);
                        }
                        if let Some(btn) = header_box.last_child().and_downcast::<gtk::Button>() {
                            btn.set_visible(set_id != 0);
                        }
                        header_box.set_visible(true);
                    }
                    StickerListRowData::Items(items) => {
                        header_box.set_visible(false);
                        let session = picker.imp().session.upgrade();
                        let mut child = cells_box.first_child();
                        for idx in 0..STICKER_COLUMNS {
                            let Some(btn_widget) = child else {
                                break;
                            };
                            child = btn_widget.next_sibling();
                            let Some(btn) = btn_widget.downcast_ref::<gtk::Button>() else {
                                continue;
                            };
                            let Some(widget) = btn.child().and_downcast::<Sticker>() else {
                                continue;
                            };

                            if let (Some(sticker), Some(sess)) = (items.get(idx), session.as_ref())
                            {
                                if !sticker.emoji.is_empty() {
                                    btn.set_tooltip_text(Some(&sticker.emoji));
                                } else {
                                    btn.set_tooltip_text(None);
                                }
                                widget.update_sticker(sticker.clone(), false, sess.clone());
                                btn.set_visible(true);
                            } else {
                                widget.pause_animation();
                                btn.set_tooltip_text(None);
                                btn.set_visible(false);
                            }
                        }
                        cells_box.set_visible(true);
                    }
                }
            }
        ));

        factory.connect_unbind(|_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(row_root) = list_item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            if let Some(cells_box) = row_root.last_child().and_downcast::<gtk::Box>() {
                let mut child = cells_box.first_child();
                while let Some(w) = child {
                    child = w.next_sibling();
                    if let Some(btn) = w.downcast_ref::<gtk::Button>() {
                        if let Some(widget) = btn.child().and_downcast::<Sticker>() {
                            widget.pause_animation();
                        }
                    }
                }
            }
        });

        let list_view = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .css_classes(["picker-section-list"])
            .build();

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&list_view)
            .build();

        container.append(&strip_scrolled);
        container.append(&search_row);
        container.append(&status_label);
        container.append(&scrolled);

        imp.sticker_search_entry.replace(Some(search_entry.clone()));
        imp.sticker_mood_bar.replace(Some(mood_bar));
        imp.sticker_pack_strip.replace(Some(pack_strip));
        imp.sticker_list_view.replace(Some(list_view));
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

    fn rebuild_sticker_sections(&self) {
        let imp = self.imp();
        let mut rows: Vec<StickerListRowData> = Vec::new();
        let mut positions: HashMap<String, u32> = HashMap::new();

        let recents = imp.sticker_recents.borrow().clone();
        if !recents.is_empty() {
            positions.insert("recent".to_string(), rows.len() as u32);
            rows.push(StickerListRowData::Header {
                title: gettext("Recent"),
                set_id: 0,
            });
            for chunk in recents.chunks(STICKER_COLUMNS) {
                rows.push(StickerListRowData::Items(chunk.to_vec()));
            }
        }

        let favorites = imp.sticker_favorites.borrow().clone();
        if !favorites.is_empty() {
            positions.insert("favorites".to_string(), rows.len() as u32);
            rows.push(StickerListRowData::Header {
                title: gettext("Favorites"),
                set_id: 0,
            });
            for chunk in favorites.chunks(STICKER_COLUMNS) {
                rows.push(StickerListRowData::Items(chunk.to_vec()));
            }
        }

        let installed = imp.sticker_installed_sets.borrow().clone();
        let cache = imp.sticker_pack_cache.borrow();
        for set in &installed {
            let stickers = cache
                .get(&set.id)
                .cloned()
                .unwrap_or_else(|| set.covers.clone());
            if stickers.is_empty() {
                continue;
            }
            positions.insert(format!("pack:{}", set.id), rows.len() as u32);
            rows.push(StickerListRowData::Header {
                title: set.title.clone(),
                set_id: set.id,
            });
            for chunk in stickers.chunks(STICKER_COLUMNS) {
                rows.push(StickerListRowData::Items(chunk.to_vec()));
            }
        }
        drop(cache);

        imp.sticker_section_positions.replace(positions);
        self.apply_sticker_rows(&rows);
    }

    fn apply_sticker_rows(&self, rows: &[StickerListRowData]) {
        let imp = self.imp();
        if let Some(status) = imp.sticker_status_label.borrow().as_ref() {
            if rows.is_empty() {
                status.set_label(&gettext("No stickers found"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.sticker_store.borrow().clone() {
            let objects: Vec<glib::Object> = rows
                .iter()
                .cloned()
                .map(|r| glib::BoxedAnyObject::new(r).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn jump_to_sticker_section(&self, section_id: &str) {
        let imp = self.imp();
        imp.sticker_active_mood.replace(None);
        if let Some(entry) = imp.sticker_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        self.rebuild_sticker_sections();

        let entries = imp.sticker_strip_entries.borrow();
        Self::set_active_strip_entry(&entries, section_id);
        drop(entries);

        if let Some(&pos) = imp.sticker_section_positions.borrow().get(section_id) {
            if let Some(lv) = imp.sticker_list_view.borrow().as_ref() {
                lv.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
            }
        }
    }

    fn ensure_sticker_pack_loaded(&self, set_id: i64, gen: u64) {
        if self.imp().sticker_pack_cache.borrow().contains_key(&set_id) {
            return;
        }
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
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
                    .insert(set_id, set.stickers);
                let searching = picker
                    .imp()
                    .sticker_search_entry
                    .borrow()
                    .as_ref()
                    .is_some_and(|e| !e.text().trim().is_empty())
                    || picker.imp().sticker_active_mood.borrow().is_some();
                if !searching {
                    picker.rebuild_sticker_sections();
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

        let Some(pack_strip) = imp.sticker_pack_strip.borrow().clone() else {
            return;
        };
        let Some(mood_bar) = imp.sticker_mood_bar.borrow().clone() else {
            return;
        };

        while let Some(child) = pack_strip.first_child() {
            pack_strip.remove(&child);
        }
        while let Some(child) = mood_bar.first_child() {
            mood_bar.remove(&child);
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
                let (favorites_res, recent_res, sets_res, cats_res) = futures::future::join4(
                    session.get_favorite_stickers(),
                    session.get_recent_stickers(false),
                    session.get_installed_sticker_sets(tdlib::enums::StickerType::Regular),
                    session.get_emoji_categories(Some(
                        tdlib::enums::EmojiCategoryType::RegularStickers,
                    )),
                )
                .await;

                if picker.imp().sticker_load_gen.get() != gen {
                    return;
                }

                // Inline Telegram mood-filter icons in search bar (♡ 👍 👎 🎉 👋)
                if let Ok(categories) = cats_res {
                    for cat in categories.into_iter().take(5) {
                        let emojis = match cat.source {
                            tdlib::enums::EmojiCategorySource::Search(src) => src.emojis,
                            tdlib::enums::EmojiCategorySource::Premium => Vec::new(),
                        };
                        if emojis.is_empty() {
                            continue;
                        }
                        let icon = CustomEmojiIcon::with_size(18);
                        icon.set_sticker(cat.icon, &session);
                        let cat_name = cat.name;
                        let btn = gtk::Button::builder()
                            .child(&icon)
                            .tooltip_text(&cat_name)
                            .focus_on_click(false)
                            .valign(gtk::Align::Center)
                            .css_classes(["flat", "circular", "picker-mood-btn"])
                            .build();
                        btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.filter_stickers_by_mood(cat_name.clone(), emojis.clone());
                            }
                        ));
                        mood_bar.append(&btn);
                    }
                }

                let mut entries = Vec::new();
                let mut first_id: Option<String> = None;

                let recents = recent_res.unwrap_or_default();
                if !recents.is_empty() {
                    let btn = gtk::Button::builder()
                        .icon_name("tg-clock-symbolic")
                        .tooltip_text(gettext("Recent"))
                        .focus_on_click(false)
                        .valign(gtk::Align::Center)
                        .css_classes(["flat", "circular", "picker-strip-btn"])
                        .build();
                    btn.connect_clicked(clone!(
                        #[weak]
                        picker,
                        move |_| picker.jump_to_sticker_section("recent")
                    ));
                    pack_strip.append(&btn);
                    if first_id.is_none() {
                        first_id = Some("recent".to_string());
                    }
                    entries.push(StripEntry {
                        id: "recent".to_string(),
                        button: btn,
                        outline_icon: Some("tg-clock-symbolic"),
                        filled_icon: Some("tg-clock-filled-symbolic"),
                    });
                }
                picker.imp().sticker_recents.replace(recents);

                let favorites = favorites_res.unwrap_or_default();
                if !favorites.is_empty() {
                    let btn = gtk::Button::builder()
                        .icon_name("tg-star-symbolic")
                        .tooltip_text(gettext("Favorites"))
                        .focus_on_click(false)
                        .valign(gtk::Align::Center)
                        .css_classes(["flat", "circular", "picker-strip-btn"])
                        .build();
                    btn.connect_clicked(clone!(
                        #[weak]
                        picker,
                        move |_| picker.jump_to_sticker_section("favorites")
                    ));
                    pack_strip.append(&btn);
                    if first_id.is_none() {
                        first_id = Some("favorites".to_string());
                    }
                    entries.push(StripEntry {
                        id: "favorites".to_string(),
                        button: btn,
                        outline_icon: Some("tg-star-symbolic"),
                        filled_icon: Some("tg-star-filled-symbolic"),
                    });
                }
                picker.imp().sticker_favorites.replace(favorites);

                let mut seen_set_ids = HashSet::new();
                let sets = sets_res.unwrap_or_default();
                for set_info in &sets {
                    seen_set_ids.insert(set_info.id);
                    let set_id = set_info.id;
                    let set_title = set_info.title.clone();
                    let pack_key = format!("pack:{set_id}");

                    let strip_btn = if let Some(cover) = set_info.covers.first() {
                        let thumb = Sticker::with_size_static(26);
                        thumb.update_sticker(cover.clone(), false, session.clone());
                        picker
                            .imp()
                            .sticker_widgets
                            .borrow_mut()
                            .push(thumb.downgrade());
                        gtk::Button::builder()
                            .child(&thumb)
                            .tooltip_text(&set_title)
                            .focus_on_click(false)
                            .valign(gtk::Align::Center)
                            .css_classes(["flat", "circular", "picker-strip-btn"])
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
                            .focus_on_click(false)
                            .valign(gtk::Align::Center)
                            .css_classes(["flat", "circular", "picker-strip-btn"])
                            .build()
                    };

                    if first_id.is_none() {
                        first_id = Some(pack_key.clone());
                    }
                    let key_for_click = pack_key.clone();
                    strip_btn.connect_clicked(clone!(
                        #[weak]
                        picker,
                        move |_| {
                            picker.ensure_sticker_pack_loaded(set_id, gen);
                            picker.jump_to_sticker_section(&key_for_click);
                        }
                    ));
                    pack_strip.append(&strip_btn);
                    entries.push(StripEntry {
                        id: pack_key,
                        button: strip_btn,
                        outline_icon: None,
                        filled_icon: None,
                    });
                }

                picker
                    .imp()
                    .sticker_pack_cache
                    .borrow_mut()
                    .retain(|id, _| seen_set_ids.contains(id));
                let set_ids: Vec<i64> = sets.iter().map(|s| s.id).collect();
                picker.imp().sticker_installed_sets.replace(sets);

                if let Some(ref fid) = first_id {
                    Self::set_active_strip_entry(&entries, fid);
                }
                picker.imp().sticker_strip_entries.replace(entries);
                picker.rebuild_sticker_sections();

                // Prefetch the first 6 installed packs so scrolling immediately shows full sets.
                for set_id in set_ids.into_iter().take(6) {
                    picker.ensure_sticker_pack_loaded(set_id, gen);
                }
            }
        ));
    }

    fn filter_stickers_by_mood(&self, cat_name: String, emojis: Vec<String>) {
        let imp = self.imp();
        if imp.sticker_active_mood.borrow().as_deref() == Some(cat_name.as_str()) {
            imp.sticker_active_mood.replace(None);
            self.rebuild_sticker_sections();
            return;
        }
        imp.sticker_active_mood.replace(Some(cat_name.clone()));

        let gen = imp.sticker_search_gen.get().wrapping_add(1);
        imp.sticker_search_gen.set(gen);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let emojis_arg = emojis.join(" ");
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let Ok(stickers) = session
                    .search_stickers(
                        tdlib::enums::StickerType::Regular,
                        emojis_arg,
                        String::new(),
                        0,
                        45,
                    )
                    .await
                else {
                    return;
                };
                if picker.imp().sticker_search_gen.get() != gen {
                    return;
                }
                let mut rows = Vec::new();
                if !stickers.is_empty() {
                    rows.push(StickerListRowData::Header {
                        title: cat_name,
                        set_id: 0,
                    });
                    for chunk in stickers.chunks(STICKER_COLUMNS) {
                        rows.push(StickerListRowData::Items(chunk.to_vec()));
                    }
                }
                picker.apply_sticker_rows(&rows);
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
            imp.sticker_active_mood.replace(None);
            self.rebuild_sticker_sections();
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(180),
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
                    .search_stickers(
                        tdlib::enums::StickerType::Regular,
                        String::new(),
                        query,
                        0,
                        45,
                    )
                    .await
                else {
                    return;
                };

                if picker.imp().sticker_search_gen.get() != gen {
                    return;
                }

                let mut rows = Vec::new();
                if !stickers.is_empty() {
                    rows.push(StickerListRowData::Header {
                        title: gettext("Search Results"),
                        set_id: 0,
                    });
                    for chunk in stickers.chunks(STICKER_COLUMNS) {
                        rows.push(StickerListRowData::Items(chunk.to_vec()));
                    }
                }
                picker.apply_sticker_rows(&rows);
            }
        ));
    }
}
