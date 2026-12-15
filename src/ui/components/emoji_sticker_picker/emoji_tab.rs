use std::collections::{HashMap, HashSet};

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::cells::EmojiGridCell;
use super::emoji_catalog::{
    build_horizontal_strip_scrolled, DEFAULT_RECENT_EMOJIS, STANDARD_CATEGORIES,
};
use super::{
    EmojiGridItem, EmojiListRowData, EmojiStickerPicker, StripEntry, MAX_RECENT_EMOJIS,
};
use crate::ui::components::custom_emoji::{CustomEmojiCache, CustomEmojiIcon};
use crate::utils;

const EMOJI_COLUMNS: usize = 8;

impl EmojiStickerPicker {
    pub(super) fn build_emoji_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(4)
            .margin_start(6)
            .margin_end(6)
            .build();

        // 1. Top horizontal category & installed Custom Emoji pack strip (zero scrollbar slider!)
        let emoji_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        let strip_scrolled = build_horizontal_strip_scrolled(&emoji_strip);

        // 2. Pill search bar with inline Telegram getEmojiCategories mood filters (♡ 👍 👎 🎉 😊)
        let search_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["picker-search-bar"])
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search emoji…"))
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

        // 3. Virtualized sectioned GtkListView (Headers + 8-column Emoji rows)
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
                    .spacing(6)
                    .margin_top(8)
                    .margin_bottom(4)
                    .margin_start(4)
                    .visible(false)
                    .build();
                let header_label = gtk::Label::builder()
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["picker-section-header"])
                    .build();
                let lock_icon = gtk::Image::builder()
                    .icon_name("tg-lock-symbolic")
                    .pixel_size(12)
                    .css_classes(["dim-label"])
                    .visible(false)
                    .build();
                header_box.append(&header_label);
                header_box.append(&lock_icon);

                let cells_box = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .homogeneous(true)
                    .spacing(2)
                    .visible(false)
                    .build();

                for col_idx in 0..EMOJI_COLUMNS {
                    let cell = EmojiGridCell::new();
                    let btn = gtk::Button::builder()
                        .child(&cell)
                        .focus_on_click(false)
                        .css_classes(["flat", "picker-emoji-cell"])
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
                        let item = match &*obj.borrow::<EmojiListRowData>() {
                            EmojiListRowData::Items(items) => items.get(col_idx).cloned(),
                            EmojiListRowData::Header { .. } => None,
                        };
                        if let Some(data) = item {
                            picker.activate_emoji_item(data);
                        }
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

                let row_data = obj.borrow::<EmojiListRowData>().clone();
                match row_data {
                    EmojiListRowData::Header {
                        title,
                        is_premium_locked,
                    } => {
                        cells_box.set_visible(false);
                        if let Some(lbl) = header_box.first_child().and_downcast::<gtk::Label>() {
                            lbl.set_label(&title);
                        }
                        if let Some(lock) = header_box.last_child().and_downcast::<gtk::Image>() {
                            lock.set_visible(is_premium_locked);
                        }
                        header_box.set_visible(true);
                    }
                    EmojiListRowData::Items(items) => {
                        header_box.set_visible(false);
                        let session = picker.imp().session.upgrade();
                        let mut child = cells_box.first_child();
                        for idx in 0..EMOJI_COLUMNS {
                            let Some(btn_widget) = child else {
                                break;
                            };
                            child = btn_widget.next_sibling();
                            let Some(btn) = btn_widget.downcast_ref::<gtk::Button>() else {
                                continue;
                            };
                            let Some(cell) = btn.child().and_downcast::<EmojiGridCell>() else {
                                continue;
                            };

                            if let Some(item) = items.get(idx) {
                                match item {
                                    EmojiGridItem::TelegramSticker(sticker) => {
                                        if let Some(ref sess) = session {
                                            cell.bind_sticker(sticker.clone(), sess);
                                        } else {
                                            cell.unbind();
                                        }
                                    }
                                    EmojiGridItem::StandardEmoji(emoji) => {
                                        cell.bind_standard(emoji);
                                    }
                                }
                                btn.set_visible(true);
                            } else {
                                cell.unbind();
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
                        if let Some(cell) = btn.child().and_downcast::<EmojiGridCell>() {
                            cell.unbind();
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

        imp.emoji_search_entry.replace(Some(search_entry.clone()));
        imp.emoji_mood_bar.replace(Some(mood_bar));
        imp.emoji_strip.replace(Some(emoji_strip));
        imp.emoji_list_view.replace(Some(list_view));
        imp.emoji_status_label.replace(Some(status_label));
        imp.emoji_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.on_emoji_search_changed(entry.text().as_str());
            }
        ));

        // Seed standard emoji sections immediately so the picker is never blank even offline.
        self.rebuild_emoji_sections();

        container.upcast()
    }

    fn activate_emoji_item(&self, item: EmojiGridItem) {
        self.record_recent_emoji(item.clone());
        match item {
            EmojiGridItem::TelegramSticker(sticker) => {
                let custom_id = match &sticker.full_type {
                    tdlib::enums::StickerFullType::CustomEmoji(d) => d.custom_emoji_id,
                    _ => sticker.id,
                };
                self.emit_custom_emoji_picked(custom_id, &sticker.emoji);
            }
            EmojiGridItem::StandardEmoji(emoji) => {
                self.emit_emoji_picked(&emoji);
            }
        }
    }

    fn record_recent_emoji(&self, item: EmojiGridItem) {
        let mut recent = self.imp().recent_emojis.borrow_mut();
        recent.retain(|existing| match (existing, &item) {
            (EmojiGridItem::TelegramSticker(a), EmojiGridItem::TelegramSticker(b)) => a.id != b.id,
            (EmojiGridItem::StandardEmoji(a), EmojiGridItem::StandardEmoji(b)) => a != b,
            _ => true,
        });
        recent.push_front(item);
        while recent.len() > MAX_RECENT_EMOJIS {
            recent.pop_back();
        }
    }

    fn is_user_premium(&self) -> bool {
        self.imp()
            .session
            .upgrade()
            .and_then(|s| s.me())
            .is_some_and(|me| me.is_premium())
    }

    fn rebuild_emoji_sections(&self) {
        let imp = self.imp();
        let mut rows: Vec<EmojiListRowData> = Vec::new();
        let mut positions: HashMap<String, u32> = HashMap::new();

        // 1. Recents section
        let recent_items: Vec<EmojiGridItem> = {
            let stored = imp.recent_emojis.borrow();
            if stored.is_empty() {
                DEFAULT_RECENT_EMOJIS
                    .iter()
                    .map(|e| EmojiGridItem::StandardEmoji((*e).to_string()))
                    .collect()
            } else {
                stored.iter().cloned().collect()
            }
        };
        if !recent_items.is_empty() {
            positions.insert("recent".to_string(), rows.len() as u32);
            rows.push(EmojiListRowData::Header {
                title: gettext("Recent"),
                is_premium_locked: false,
            });
            for chunk in recent_items.chunks(EMOJI_COLUMNS) {
                rows.push(EmojiListRowData::Items(chunk.to_vec()));
            }
        }

        // 2. All 8 Standard Telegram Unicode Emoji Categories
        for cat in STANDARD_CATEGORIES {
            positions.insert(cat.id.to_string(), rows.len() as u32);
            rows.push(EmojiListRowData::Header {
                title: cat.localized_title(),
                is_premium_locked: false,
            });
            let items: Vec<EmojiGridItem> = cat
                .emojis
                .iter()
                .map(|e| EmojiGridItem::StandardEmoji((*e).to_string()))
                .collect();
            for chunk in items.chunks(EMOJI_COLUMNS) {
                rows.push(EmojiListRowData::Items(chunk.to_vec()));
            }
        }

        // 3. User's Installed Telegram Custom Emoji Packs
        let is_premium = self.is_user_premium();
        let installed = imp.emoji_installed_sets.borrow().clone();
        let pack_cache = imp.emoji_pack_cache.borrow();
        for set in &installed {
            let stickers = pack_cache
                .get(&set.id)
                .cloned()
                .unwrap_or_else(|| set.covers.clone());
            if stickers.is_empty() {
                continue;
            }
            let key = format!("pack:{}", set.id);
            positions.insert(key, rows.len() as u32);
            rows.push(EmojiListRowData::Header {
                title: set.title.clone(),
                is_premium_locked: !is_premium,
            });
            let items: Vec<EmojiGridItem> = stickers
                .into_iter()
                .map(EmojiGridItem::TelegramSticker)
                .collect();
            for chunk in items.chunks(EMOJI_COLUMNS) {
                rows.push(EmojiListRowData::Items(chunk.to_vec()));
            }
        }
        drop(pack_cache);

        imp.emoji_section_positions.replace(positions);
        self.apply_emoji_rows(&rows);
    }

    fn apply_emoji_rows(&self, rows: &[EmojiListRowData]) {
        let imp = self.imp();
        if let Some(status) = imp.emoji_status_label.borrow().as_ref() {
            if rows.is_empty() {
                status.set_label(&gettext("No emoji found"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.emoji_store.borrow().clone() {
            let objects: Vec<glib::Object> = rows
                .iter()
                .cloned()
                .map(|r| glib::BoxedAnyObject::new(r).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn jump_to_emoji_section(&self, section_id: &str) {
        let imp = self.imp();
        // Clear any active search or mood filter first so full sections are visible.
        imp.emoji_active_mood.replace(None);
        if let Some(entry) = imp.emoji_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        self.rebuild_emoji_sections();

        let entries = imp.emoji_strip_entries.borrow();
        Self::set_active_strip_entry(&entries, section_id);
        drop(entries);

        if let Some(&pos) = imp.emoji_section_positions.borrow().get(section_id) {
            if let Some(lv) = imp.emoji_list_view.borrow().as_ref() {
                lv.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
            }
        }
    }

    fn emit_emoji_picked(&self, emoji: &str) {
        if let Some(cb) = self.imp().on_emoji_picked.borrow().clone() {
            cb(emoji);
        }
    }

    fn emit_custom_emoji_picked(&self, custom_emoji_id: i64, fallback_emoji: &str) {
        if let Some(cb) = self.imp().on_custom_emoji_picked.borrow().clone() {
            cb(custom_emoji_id, fallback_emoji);
            return;
        }
        if !fallback_emoji.is_empty() {
            self.emit_emoji_picked(fallback_emoji);
        }
    }

    fn on_emoji_search_changed(&self, raw_query: &str) {
        let imp = self.imp();
        if let Some(id) = imp.emoji_search_timer.take() {
            id.remove();
        }

        let query = raw_query.trim().to_string();
        let gen = imp.emoji_search_gen.get().wrapping_add(1);
        imp.emoji_search_gen.set(gen);

        if query.is_empty() {
            imp.emoji_active_mood.replace(None);
            self.rebuild_emoji_sections();
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(180),
            clone!(
                #[weak(rename_to = picker)]
                self,
                move || {
                    picker.imp().emoji_search_timer.take();
                    picker.run_tdlib_emoji_search(query, gen);
                }
            ),
        );
        imp.emoji_search_timer.replace(Some(timer_id));
    }

    fn run_tdlib_emoji_search(&self, query: String, gen: u64) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (emoji_res, custom_res) = futures::future::join(
                    session.search_emojis(query.clone()),
                    session.search_stickers(
                        tdlib::enums::StickerType::CustomEmoji,
                        String::new(),
                        query,
                        0,
                        48,
                    ),
                )
                .await;

                if picker.imp().emoji_search_gen.get() != gen {
                    return;
                }

                let mut rows = Vec::new();
                let mut seen = HashSet::new();
                let mut std_items = Vec::new();
                if let Ok(keywords) = emoji_res {
                    for kw in keywords.into_iter().take(48) {
                        if seen.insert(kw.emoji.clone()) {
                            std_items.push(EmojiGridItem::StandardEmoji(kw.emoji));
                        }
                    }
                }
                if !std_items.is_empty() {
                    rows.push(EmojiListRowData::Header {
                        title: gettext("Emoji"),
                        is_premium_locked: false,
                    });
                    for chunk in std_items.chunks(EMOJI_COLUMNS) {
                        rows.push(EmojiListRowData::Items(chunk.to_vec()));
                    }
                }
                if let Ok(stickers) = custom_res {
                    if !stickers.is_empty() {
                        let is_premium = picker.is_user_premium();
                        rows.push(EmojiListRowData::Header {
                            title: gettext("Custom Emoji"),
                            is_premium_locked: !is_premium,
                        });
                        let items: Vec<EmojiGridItem> = stickers
                            .into_iter()
                            .map(|s| {
                                CustomEmojiCache::insert_sticker(s.clone());
                                EmojiGridItem::TelegramSticker(s)
                            })
                            .collect();
                        for chunk in items.chunks(EMOJI_COLUMNS) {
                            rows.push(EmojiListRowData::Items(chunk.to_vec()));
                        }
                    }
                }
                picker.apply_emoji_rows(&rows);
            }
        ));
    }

    fn filter_by_mood_category(&self, cat_name: String, emojis: Vec<String>) {
        let imp = self.imp();
        if imp.emoji_active_mood.borrow().as_deref() == Some(cat_name.as_str()) {
            imp.emoji_active_mood.replace(None);
            self.rebuild_emoji_sections();
            return;
        }
        imp.emoji_active_mood.replace(Some(cat_name.clone()));

        let gen = imp.emoji_search_gen.get().wrapping_add(1);
        imp.emoji_search_gen.set(gen);

        let std_items: Vec<EmojiGridItem> = emojis
            .iter()
            .cloned()
            .map(EmojiGridItem::StandardEmoji)
            .collect();
        let mut initial_rows = vec![EmojiListRowData::Header {
            title: cat_name.clone(),
            is_premium_locked: false,
        }];
        for chunk in std_items.chunks(EMOJI_COLUMNS) {
            initial_rows.push(EmojiListRowData::Items(chunk.to_vec()));
        }
        self.apply_emoji_rows(&initial_rows);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let emojis_arg = emojis.join(" ");
        if emojis_arg.is_empty() {
            return;
        }
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let Ok(stickers) = session
                    .search_stickers(
                        tdlib::enums::StickerType::CustomEmoji,
                        emojis_arg,
                        String::new(),
                        0,
                        40,
                    )
                    .await
                else {
                    return;
                };
                if picker.imp().emoji_search_gen.get() != gen {
                    return;
                }
                if stickers.is_empty() {
                    return;
                }
                let mut rows = initial_rows;
                rows.push(EmojiListRowData::Header {
                    title: gettext("Custom Emoji"),
                    is_premium_locked: !picker.is_user_premium(),
                });
                let custom_items: Vec<EmojiGridItem> = stickers
                    .into_iter()
                    .map(|s| {
                        CustomEmojiCache::insert_sticker(s.clone());
                        EmojiGridItem::TelegramSticker(s)
                    })
                    .collect();
                for chunk in custom_items.chunks(EMOJI_COLUMNS) {
                    rows.push(EmojiListRowData::Items(chunk.to_vec()));
                }
                picker.apply_emoji_rows(&rows);
            }
        ));
    }

    pub(super) fn load_custom_emoji_packs(&self) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let imp = self.imp();
        imp.custom_emoji_loaded.set(true);
        let gen = imp.emoji_load_gen.get().wrapping_add(1);
        imp.emoji_load_gen.set(gen);

        let Some(strip) = imp.emoji_strip.borrow().clone() else {
            return;
        };
        let Some(mood_bar) = imp.emoji_mood_bar.borrow().clone() else {
            return;
        };

        // Populate top strip immediately with Recents + 8 Standard Categories
        while let Some(child) = strip.first_child() {
            strip.remove(&child);
        }
        while let Some(child) = mood_bar.first_child() {
            mood_bar.remove(&child);
        }

        let mut entries = Vec::new();
        let recent_btn = gtk::Button::builder()
            .icon_name("tg-clock-filled-symbolic")
            .tooltip_text(gettext("Recent"))
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular", "picker-strip-btn", "active"])
            .build();
        recent_btn.connect_clicked(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| picker.jump_to_emoji_section("recent")
        ));
        strip.append(&recent_btn);
        entries.push(StripEntry {
            id: "recent".to_string(),
            button: recent_btn,
            outline_icon: Some("tg-clock-symbolic"),
            filled_icon: Some("tg-clock-filled-symbolic"),
        });

        for cat in STANDARD_CATEGORIES {
            let btn = gtk::Button::builder()
                .icon_name(cat.outline_icon)
                .tooltip_text(cat.localized_title())
                .focus_on_click(false)
                .valign(gtk::Align::Center)
                .css_classes(["flat", "circular", "picker-strip-btn"])
                .build();
            let cat_id = cat.id;
            btn.connect_clicked(clone!(
                #[weak(rename_to = picker)]
                self,
                move |_| picker.jump_to_emoji_section(cat_id)
            ));
            strip.append(&btn);
            entries.push(StripEntry {
                id: cat.id.to_string(),
                button: btn,
                outline_icon: Some(cat.outline_icon),
                filled_icon: Some(cat.filled_icon),
            });
        }
        imp.emoji_strip_entries.replace(entries);
        self.rebuild_emoji_sections();

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (cats_res, installed_res, trending_res) = futures::future::join3(
                    session.get_emoji_categories(Some(tdlib::enums::EmojiCategoryType::Default)),
                    session.get_installed_sticker_sets(tdlib::enums::StickerType::CustomEmoji),
                    session.get_trending_sticker_sets(
                        tdlib::enums::StickerType::CustomEmoji,
                        0,
                        10,
                    ),
                )
                .await;

                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }

                // 1. Inline Telegram mood-filter icons inside the search bar (♡ 👍 👎 🎉 😊)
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
                                picker.filter_by_mood_category(cat_name.clone(), emojis.clone());
                            }
                        ));
                        mood_bar.append(&btn);
                    }
                }

                // 2. Installed + trending Telegram Custom Emoji packs appended to top strip + sections
                let is_premium = picker.is_user_premium();
                let mut packs: Vec<tdlib::types::StickerSetInfo> = Vec::new();
                let mut seen_pack_ids: HashSet<i64> = HashSet::new();
                if let Ok(installed) = installed_res {
                    for set_info in installed {
                        if seen_pack_ids.insert(set_info.id) {
                            packs.push(set_info);
                        }
                    }
                }
                if let Ok(trending) = trending_res {
                    for set_info in trending {
                        if seen_pack_ids.insert(set_info.id) {
                            packs.push(set_info);
                        }
                    }
                }

                if !packs.is_empty() {
                    for set_info in &packs {
                        for cover in &set_info.covers {
                            CustomEmojiCache::insert_sticker(cover.clone());
                        }
                    }

                    let mut new_entries = Vec::new();
                    for set_info in &packs {
                        let btn = make_pack_strip_button(
                            set_info.covers.first().cloned(),
                            &set_info.title,
                            !is_premium,
                            &session,
                        );
                        let set_id = set_info.id;
                        let pack_key = format!("pack:{set_id}");
                        btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.ensure_custom_emoji_pack_loaded(set_id, gen);
                                picker.jump_to_emoji_section(&pack_key);
                            }
                        ));
                        strip.append(&btn);
                        new_entries.push(StripEntry {
                            id: format!("pack:{set_id}"),
                            button: btn,
                            outline_icon: None,
                            filled_icon: None,
                        });
                    }
                    picker
                        .imp()
                        .emoji_strip_entries
                        .borrow_mut()
                        .extend(new_entries);
                    let set_ids: Vec<i64> = packs.iter().map(|s| s.id).collect();
                    picker.imp().emoji_installed_sets.replace(packs);
                    picker.rebuild_emoji_sections();

                    // Prefetch the first 4 custom emoji packs cleanly in the background.
                    for set_id in set_ids.into_iter().take(4) {
                        picker.ensure_custom_emoji_pack_loaded(set_id, gen);
                    }
                }
            }
        ));
    }

    fn ensure_custom_emoji_pack_loaded(&self, set_id: i64, gen: u64) {
        if self.imp().emoji_pack_cache.borrow().contains_key(&set_id) {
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
                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }
                for sticker in &set.stickers {
                    CustomEmojiCache::insert_sticker(sticker.clone());
                }
                picker
                    .imp()
                    .emoji_pack_cache
                    .borrow_mut()
                    .insert(set_id, set.stickers);
                let searching = picker
                    .imp()
                    .emoji_search_entry
                    .borrow()
                    .as_ref()
                    .is_some_and(|e| !e.text().trim().is_empty())
                    || picker.imp().emoji_active_mood.borrow().is_some();
                if !searching {
                    picker.rebuild_emoji_sections();
                }
            }
        ));
    }
}

fn make_pack_strip_button(
    cover: Option<tdlib::types::Sticker>,
    tooltip: &str,
    locked: bool,
    session: &crate::model::ClientStateSession,
) -> gtk::Button {
    let inner: gtk::Widget = if let Some(sticker) = cover {
        let icon = CustomEmojiIcon::with_size(24);
        icon.set_sticker(sticker, session);
        icon.upcast()
    } else {
        let fallback = tooltip
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "E".to_string());
        gtk::Label::new(Some(&fallback)).upcast()
    };

    let child: gtk::Widget = if locked {
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&inner));
        let lock = gtk::Image::builder()
            .icon_name("tg-lock-symbolic")
            .pixel_size(10)
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .css_classes(["picker-pack-lock"])
            .build();
        overlay.add_overlay(&lock);
        overlay.upcast()
    } else {
        inner
    };

    gtk::Button::builder()
        .child(&child)
        .tooltip_text(tooltip)
        .focus_on_click(false)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular", "picker-strip-btn"])
        .build()
}
