use std::collections::HashSet;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::cells::EmojiGridCell;
use super::{create_section_label, EmojiGridItem, EmojiStickerPicker, MAX_RECENT_EMOJIS};
use crate::ui::components::custom_emoji::{CustomEmojiCache, CustomEmojiIcon};
use crate::utils;

impl EmojiStickerPicker {
    pub(super) fn build_emoji_tab(&self) -> gtk::Widget {
        let imp = self.imp();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search Telegram emoji…"))
            .hexpand(true)
            .build();

        let strip_scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let emoji_strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        strip_scrolled.set_child(Some(&emoji_strip));

        let title_label = create_section_label(&gettext("Emoji"));
        title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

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
            list_item.set_child(Some(&EmojiGridCell::new()));
        });

        factory.connect_bind(clone!(
            #[weak(rename_to = picker)]
            self,
            move |_, list_item| {
                let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(item) = list_item.item().and_downcast::<glib::BoxedAnyObject>() else {
                    return;
                };
                let Some(cell) = list_item.child().and_downcast::<EmojiGridCell>() else {
                    return;
                };

                let grid_item = item.borrow::<EmojiGridItem>().clone();
                match grid_item {
                    EmojiGridItem::TelegramSticker(sticker) => {
                        if let Some(session) = picker.imp().session.upgrade() {
                            cell.bind_sticker(sticker, &session);
                        } else {
                            cell.unbind();
                        }
                    }
                    EmojiGridItem::StandardEmoji(emoji) => {
                        cell.bind_standard(&emoji);
                    }
                }
            }
        ));

        factory.connect_unbind(|_, list_item| {
            let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let Some(cell) = list_item.child().and_downcast::<EmojiGridCell>() {
                cell.unbind();
            }
        });

        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(6)
            .max_columns(8)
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
                    let grid_item = item.borrow::<EmojiGridItem>().clone();
                    picker.record_recent_emoji(grid_item.clone());
                    match grid_item {
                        EmojiGridItem::TelegramSticker(sticker) => {
                            let custom_id = match &sticker.full_type {
                                tdlib::enums::StickerFullType::CustomEmoji(d) => {
                                    d.custom_emoji_id
                                }
                                _ => sticker.id,
                            };
                            picker.emit_custom_emoji_picked(custom_id, &sticker.emoji);
                        }
                        EmojiGridItem::StandardEmoji(emoji) => {
                            picker.emit_emoji_picked(&emoji);
                        }
                    }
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
        container.append(&title_label);
        container.append(&status_label);
        container.append(&scrolled);

        imp.emoji_search_entry.replace(Some(search_entry.clone()));
        imp.emoji_strip.replace(Some(emoji_strip));
        imp.emoji_title_label.replace(Some(title_label));
        imp.emoji_status_label.replace(Some(status_label));
        imp.emoji_store.replace(Some(store));

        search_entry.connect_search_changed(clone!(
            #[weak(rename_to = picker)]
            self,
            move |entry| {
                picker.on_emoji_search_changed(entry.text().as_str());
            }
        ));

        container.upcast()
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

    fn set_emoji_grid_items(
        &self,
        title: &str,
        set_id: i64,
        items: &[EmojiGridItem],
        remember_as_active: bool,
    ) {
        let imp = self.imp();
        if remember_as_active {
            imp.emoji_active_set_id.set(set_id);
            imp.emoji_active_title.replace(title.to_string());
            imp.emoji_active_items.replace(items.to_vec());
        }
        if let Some(lbl) = imp.emoji_title_label.borrow().clone() {
            lbl.set_label(title);
        }
        if let Some(status) = imp.emoji_status_label.borrow().clone() {
            if items.is_empty() {
                status.set_label(&gettext("No emoji found"));
                status.set_visible(true);
            } else {
                status.set_visible(false);
            }
        }
        if let Some(store) = imp.emoji_store.borrow().clone() {
            let objects: Vec<glib::Object> = items
                .iter()
                .cloned()
                .map(|it| glib::BoxedAnyObject::new(it).upcast())
                .collect();
            store.splice(0, store.n_items(), &objects);
        }
    }

    fn select_telegram_emoji_category(&self, name: String, emojis: Vec<String>) {
        let imp = self.imp();
        if let Some(entry) = imp.emoji_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        // Show the category's Telegram server emoji list immediately, then enrich with
        // Telegram server Custom Emoji graphics for this category.
        let initial_items: Vec<EmojiGridItem> = emojis
            .iter()
            .cloned()
            .map(EmojiGridItem::StandardEmoji)
            .collect();
        self.set_emoji_grid_items(&name, 0, &initial_items, true);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let query = emojis.join("");
        if query.is_empty() {
            return;
        }
        let gen = imp.emoji_load_gen.get();
        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let res = session
                    .search_stickers(
                        tdlib::enums::StickerType::CustomEmoji,
                        query,
                        String::new(),
                        0,
                        64,
                    )
                    .await;
                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }
                if let Ok(stickers) = res {
                    if !stickers.is_empty()
                        && picker.imp().emoji_active_title.borrow().as_str() == name
                        && picker.imp().emoji_active_set_id.get() == 0
                    {
                        let mut combined: Vec<EmojiGridItem> = stickers
                            .into_iter()
                            .map(|s| {
                                CustomEmojiCache::insert_sticker(s.clone());
                                EmojiGridItem::TelegramSticker(s)
                            })
                            .collect();
                        combined.extend(initial_items);
                        picker.set_emoji_grid_items(&name, 0, &combined, true);
                    }
                }
            }
        ));
    }

    fn select_custom_emoji_pack(
        &self,
        set_id: i64,
        title: String,
        covers: Vec<tdlib::types::Sticker>,
    ) {
        let imp = self.imp();
        if let Some(entry) = imp.emoji_search_entry.borrow().clone() {
            if !entry.text().is_empty() {
                entry.set_text("");
            }
        }
        if let Some(cached) = imp.emoji_pack_cache.borrow().get(&set_id).cloned() {
            let items: Vec<EmojiGridItem> = cached
                .into_iter()
                .map(EmojiGridItem::TelegramSticker)
                .collect();
            self.set_emoji_grid_items(&title, set_id, &items, true);
            return;
        }
        let cover_items: Vec<EmojiGridItem> = covers
            .into_iter()
            .map(|s| {
                CustomEmojiCache::insert_sticker(s.clone());
                EmojiGridItem::TelegramSticker(s)
            })
            .collect();
        self.set_emoji_grid_items(&title, set_id, &cover_items, true);

        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let gen = imp.emoji_load_gen.get();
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
                    .insert(set_id, set.stickers.clone());
                if picker.imp().emoji_active_set_id.get() == set_id {
                    let items: Vec<EmojiGridItem> = set
                        .stickers
                        .into_iter()
                        .map(EmojiGridItem::TelegramSticker)
                        .collect();
                    picker.set_emoji_grid_items(&title, set_id, &items, true);
                }
            }
        ));
    }

    fn emit_emoji_picked(&self, emoji: &str) {
        let cb = self.imp().on_emoji_picked.borrow().clone();
        if let Some(cb) = cb {
            cb(emoji);
        }
    }

    fn emit_custom_emoji_picked(&self, custom_emoji_id: i64, fallback_emoji: &str) {
        let custom_cb = self.imp().on_custom_emoji_picked.borrow().clone();
        if let Some(cb) = custom_cb {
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
            let title = imp.emoji_active_title.borrow().clone();
            let set_id = imp.emoji_active_set_id.get();
            let items = imp.emoji_active_items.borrow().clone();
            self.set_emoji_grid_items(&title, set_id, &items, false);
            return;
        }

        let timer_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(200),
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
                let (custom_res, emoji_res) = futures::future::join(
                    session.search_stickers(
                        tdlib::enums::StickerType::CustomEmoji,
                        query.clone(),
                        query.clone(),
                        0,
                        48,
                    ),
                    session.search_emojis(query),
                )
                .await;

                if picker.imp().emoji_search_gen.get() != gen {
                    return;
                }

                let mut results = Vec::new();
                if let Ok(stickers) = custom_res {
                    for s in stickers {
                        CustomEmojiCache::insert_sticker(s.clone());
                        results.push(EmojiGridItem::TelegramSticker(s));
                    }
                }
                let mut seen = HashSet::new();
                if let Ok(emoji_keywords) = emoji_res {
                    for kw in emoji_keywords.into_iter().take(48) {
                        if seen.insert(kw.emoji.clone()) {
                            results.push(EmojiGridItem::StandardEmoji(kw.emoji));
                        }
                    }
                }
                picker.set_emoji_grid_items(&gettext("Search Results"), 0, &results, false);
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

        let strip = imp.emoji_strip.borrow().clone();
        let Some(strip) = strip else {
            return;
        };

        while let Some(child) = strip.first_child() {
            strip.remove(&child);
        }
        if let Some(store) = imp.emoji_store.borrow().clone() {
            store.remove_all();
        }
        if let Some(status) = imp.emoji_status_label.borrow().clone() {
            status.set_label(&gettext("Loading Telegram emoji…"));
            status.set_visible(true);
        }

        utils::spawn(clone!(
            #[weak(rename_to = picker)]
            self,
            #[weak]
            session,
            async move {
                let (cats_res, installed_res, trending_res) = futures::future::join3(
                    session.get_emoji_categories(Some(tdlib::enums::EmojiCategoryType::Default)),
                    session.get_installed_sticker_sets(tdlib::enums::StickerType::CustomEmoji),
                    session.get_trending_sticker_sets(tdlib::enums::StickerType::CustomEmoji, 0, 20),
                )
                .await;

                if picker.imp().emoji_load_gen.get() != gen {
                    return;
                }

                // Recent button
                let recent_btn = gtk::Button::builder()
                    .icon_name("document-open-recent-symbolic")
                    .tooltip_text(gettext("Recently Used"))
                    .css_classes(["flat"])
                    .build();
                recent_btn.connect_clicked(clone!(
                    #[weak]
                    picker,
                    move |_| {
                        if let Some(entry) = picker.imp().emoji_search_entry.borrow().clone() {
                            if !entry.text().is_empty() {
                                entry.set_text("");
                            }
                        }
                        let items: Vec<EmojiGridItem> =
                            picker.imp().recent_emojis.borrow().iter().cloned().collect();
                        picker.set_emoji_grid_items(&gettext("Recently Used"), 0, &items, true);
                    }
                ));
                strip.append(&recent_btn);

                let mut selected_initial = false;
                let mut seen_pack_ids = HashSet::new();

                // 1. Official Telegram Server Emoji Categories (with real Telegram server icons)
                if let Ok(categories) = cats_res {
                    for cat in categories {
                        let emojis = match cat.source {
                            tdlib::enums::EmojiCategorySource::Search(src) => src.emojis,
                            tdlib::enums::EmojiCategorySource::Premium => Vec::new(),
                        };
                        if emojis.is_empty() {
                            continue;
                        }
                        let cat_name = cat.name;
                        let btn = make_strip_button(Some(cat.icon), &cat_name, &session);

                        if !selected_initial {
                            selected_initial = true;
                            picker.select_telegram_emoji_category(cat_name.clone(), emojis.clone());
                        }

                        btn.connect_clicked(clone!(
                            #[weak]
                            picker,
                            move |_| {
                                picker.select_telegram_emoji_category(
                                    cat_name.clone(),
                                    emojis.clone(),
                                );
                            }
                        ));
                        strip.append(&btn);
                    }
                }

                // 2. Installed & Trending Telegram Custom Emoji Packs (from Telegram servers)
                let mut packs = Vec::new();
                if let Ok(installed) = installed_res {
                    packs.extend(installed);
                }
                if let Ok(trending) = trending_res {
                    packs.extend(trending);
                }

                for set_info in packs {
                    if !seen_pack_ids.insert(set_info.id) {
                        continue;
                    }
                    let set_id = set_info.id;
                    let set_title = set_info.title.clone();
                    let covers = set_info.covers;
                    let btn = make_strip_button(covers.first().cloned(), &set_title, &session);

                    if !selected_initial {
                        selected_initial = true;
                        picker.select_custom_emoji_pack(set_id, set_title.clone(), covers.clone());
                    }

                    btn.connect_clicked(clone!(
                        #[weak]
                        picker,
                        move |_| {
                            picker.select_custom_emoji_pack(
                                set_id,
                                set_title.clone(),
                                covers.clone(),
                            );
                        }
                    ));
                    strip.append(&btn);
                }

                // Preserve cached packs for sets that are still present; drop only removed ones.
                if !seen_pack_ids.is_empty() {
                    picker
                        .imp()
                        .emoji_pack_cache
                        .borrow_mut()
                        .retain(|id, _| seen_pack_ids.contains(id));
                }

                if !selected_initial {
                    let recent_items: Vec<EmojiGridItem> =
                        picker.imp().recent_emojis.borrow().iter().cloned().collect();
                    picker.set_emoji_grid_items(&gettext("Emoji"), 0, &recent_items, true);
                }
            }
        ));
    }
}

fn make_strip_button(
    cover: Option<tdlib::types::Sticker>,
    tooltip: &str,
    session: &crate::model::ClientStateSession,
) -> gtk::Button {
    if let Some(sticker) = cover {
        let icon = CustomEmojiIcon::with_size(22);
        icon.set_sticker(sticker, session);
        gtk::Button::builder()
            .child(&icon)
            .tooltip_text(tooltip)
            .css_classes(["flat"])
            .build()
    } else {
        let fallback = tooltip
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "E".to_string());
        gtk::Button::builder()
            .label(fallback)
            .tooltip_text(tooltip)
            .css_classes(["flat"])
            .build()
    }
}
