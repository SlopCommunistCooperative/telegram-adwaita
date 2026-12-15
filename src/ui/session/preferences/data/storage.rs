use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::super::form_kit::{self, ManagedGroupRows};
use super::super::PreferencesDialog;
use crate::model;
use crate::utils;

const MB: i64 = 1024 * 1024;

const CACHE_SIZE_OPTIONS_MB: &[(i32, &str)] = &[
    (0, "Unlimited"),
    (512, "512 MB"),
    (1024, "1 GB"),
    (2048, "2 GB"),
    (5120, "5 GB"),
    (10240, "10 GB"),
];

const CACHE_TTL_OPTIONS_DAYS: &[(i32, &str)] = &[
    (3, "3 Days"),
    (7, "1 Week"),
    (30, "1 Month"),
    (90, "3 Months"),
    (0, "Forever"),
];

struct FileCategorySpec {
    title: &'static str,
    file_types: &'static [tdlib::enums::FileType],
}

const FILE_CATEGORIES: &[FileCategorySpec] = &[
    FileCategorySpec {
        title: "Photos",
        file_types: &[
            tdlib::enums::FileType::Photo,
            tdlib::enums::FileType::SelfDestructingPhoto,
            tdlib::enums::FileType::PhotoStory,
        ],
    },
    FileCategorySpec {
        title: "Videos",
        file_types: &[
            tdlib::enums::FileType::Video,
            tdlib::enums::FileType::SelfDestructingVideo,
            tdlib::enums::FileType::VideoNote,
            tdlib::enums::FileType::SelfDestructingVideoNote,
            tdlib::enums::FileType::VideoStory,
        ],
    },
    FileCategorySpec {
        title: "Documents",
        file_types: &[tdlib::enums::FileType::Document],
    },
    FileCategorySpec {
        title: "Stickers",
        file_types: &[tdlib::enums::FileType::Sticker],
    },
    FileCategorySpec {
        title: "Animations",
        file_types: &[tdlib::enums::FileType::Animation],
    },
    FileCategorySpec {
        title: "Voice Notes",
        file_types: &[
            tdlib::enums::FileType::VoiceNote,
            tdlib::enums::FileType::SelfDestructingVoiceNote,
        ],
    },
    FileCategorySpec {
        title: "Audio",
        file_types: &[tdlib::enums::FileType::Audio],
    },
    FileCategorySpec {
        title: "Profile Photos",
        file_types: &[tdlib::enums::FileType::ProfilePhoto],
    },
    FileCategorySpec {
        title: "Other",
        file_types: &[
            tdlib::enums::FileType::Thumbnail,
            tdlib::enums::FileType::SecretThumbnail,
            tdlib::enums::FileType::Wallpaper,
            tdlib::enums::FileType::NotificationSound,
            tdlib::enums::FileType::Secret,
            tdlib::enums::FileType::Secure,
            tdlib::enums::FileType::Unknown,
        ],
    },
];

fn format_storage_subtitle(size: i64, count: i32) -> String {
    let size_str = glib::format_size(size.max(0) as u64);
    let count = count.max(0);
    if count == 1 {
        format!("{size_str} • {}", gettext("1 file"))
    } else {
        format!(
            "{size_str} • {}",
            utils::freplace(gettext("{n} files"), &[("n", &count.to_string())])
        )
    }
}

pub(super) fn build_storage_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Storage & Cache")))
        .build();

    let settings = dialog.settings();
    let total_size_bytes = Rc::new(Cell::new(0_i64));

    let summary_row = adw::ActionRow::builder()
        .title(gettext("Storage Usage"))
        .subtitle(gettext("Calculating…"))
        .activatable(true)
        .build();
    summary_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    group.add(&summary_row);

    refresh_storage_summary(dialog, &summary_row, &total_size_bytes);

    summary_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        #[strong]
        total_size_bytes,
        move |_| {
            open_storage_subpage(&dialog, &summary_row, &total_size_bytes);
        }
    ));

    // Maximum Cache Size
    let size_labels: Vec<String> = CACHE_SIZE_OPTIONS_MB
        .iter()
        .map(|&(_, label)| gettext(label))
        .collect();
    let size_label_refs: Vec<&str> = size_labels.iter().map(String::as_str).collect();
    let max_size_row = adw::ComboRow::builder()
        .title(gettext("Maximum Cache Size"))
        .model(&gtk::StringList::new(&size_label_refs))
        .build();

    let current_max_mb = settings.int("cache-max-size-mb");
    let initial_size_idx = CACHE_SIZE_OPTIONS_MB
        .iter()
        .position(|&(mb, _)| mb == current_max_mb)
        .unwrap_or(0);
    max_size_row.set_selected(initial_size_idx as u32);

    max_size_row.connect_selected_notify(glib::clone!(
        #[strong]
        settings,
        move |row| {
            if let Some(&(mb, _)) = CACHE_SIZE_OPTIONS_MB.get(row.selected() as usize) {
                if let Err(err) = settings.set_int("cache-max-size-mb", mb) {
                    log::warn!("Failed to persist cache-max-size-mb: {err}");
                }
            }
        }
    ));
    group.add(&max_size_row);

    // Keep Cached Media (TTL)
    let ttl_labels: Vec<String> = CACHE_TTL_OPTIONS_DAYS
        .iter()
        .map(|&(_, label)| gettext(label))
        .collect();
    let ttl_label_refs: Vec<&str> = ttl_labels.iter().map(String::as_str).collect();
    let ttl_row = adw::ComboRow::builder()
        .title(gettext("Keep Cached Media"))
        .model(&gtk::StringList::new(&ttl_label_refs))
        .build();

    let current_ttl_days = settings.int("cache-ttl-days");
    let initial_ttl_idx = CACHE_TTL_OPTIONS_DAYS
        .iter()
        .position(|&(days, _)| days == current_ttl_days)
        .unwrap_or(2);
    ttl_row.set_selected(initial_ttl_idx as u32);

    ttl_row.connect_selected_notify(glib::clone!(
        #[strong]
        settings,
        move |row| {
            if let Some(&(days, _)) = CACHE_TTL_OPTIONS_DAYS.get(row.selected() as usize) {
                if let Err(err) = settings.set_int("cache-ttl-days", days) {
                    log::warn!("Failed to persist cache-ttl-days: {err}");
                }
            }
        }
    ));
    group.add(&ttl_row);

    // Optimize Storage with Limits
    let optimize_row = adw::ButtonRow::builder()
        .title(gettext("Optimize Storage with Limits"))
        .build();
    optimize_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        #[strong]
        settings,
        #[strong]
        total_size_bytes,
        move |btn| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let max_mb = settings.int("cache-max-size-mb");
            let ttl_days = settings.int("cache-ttl-days");
            let size_bytes = if max_mb <= 0 {
                -1
            } else {
                i64::from(max_mb) * MB
            };
            let ttl_secs = if ttl_days <= 0 {
                -1
            } else {
                ttl_days.saturating_mul(86_400)
            };
            let previous_size = total_size_bytes.get();

            btn.set_sensitive(false);
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                summary_row,
                #[weak]
                btn,
                #[strong]
                total_size_bytes,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .optimize_storage_limits(size_bytes, ttl_secs, 50)
                        .await
                    {
                        Ok(stats) => {
                            total_size_bytes.set(stats.size);
                            summary_row
                                .set_subtitle(&format_storage_subtitle(stats.size, stats.count));
                            let freed = previous_size.saturating_sub(stats.size);
                            if freed > 0 {
                                let freed_str = glib::format_size(freed as u64);
                                dialog.show_toast(&utils::freplace(
                                    gettext("Freed {size} of cached media"),
                                    &[("size", &freed_str)],
                                ));
                            } else {
                                dialog.show_toast(&gettext("Storage already within limits"));
                            }
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to optimize storage"), &err);
                        }
                    }
                    btn.set_sensitive(true);
                }
            ));
        }
    ));
    group.add(&optimize_row);

    // Clear All Cache (destructive with confirmation)
    let clear_all_row = adw::ButtonRow::builder()
        .title(gettext("Clear All Cache"))
        .build();
    clear_all_row.add_css_class("destructive-action");
    clear_all_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        #[strong]
        total_size_bytes,
        move |btn| {
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                summary_row,
                #[weak]
                btn,
                #[strong]
                total_size_bytes,
                async move {
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Clear All Cache?"),
                        &gettext(
                            "This will remove all cached media files from local storage. You can re-download them from Telegram whenever needed.",
                        ),
                        &gettext("Clear Cache"),
                    )
                    .await;
                    if !confirmed {
                        return;
                    }
                    let Some(client_id) = dialog.client_id() else {
                        return;
                    };
                    let previous_size = total_size_bytes.get();
                    btn.set_sensitive(false);

                    match model::SettingsDomain::new(client_id)
                        .clear_all_storage()
                        .await
                    {
                        Ok(stats) => {
                            total_size_bytes.set(stats.size);
                            summary_row
                                .set_subtitle(&format_storage_subtitle(stats.size, stats.count));
                            let freed = previous_size.saturating_sub(stats.size);
                            let freed_str = glib::format_size(freed as u64);
                            dialog.show_toast(&utils::freplace(
                                gettext("Cleared cache ({size} freed)"),
                                &[("size", &freed_str)],
                            ));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to clear cache"), &err);
                        }
                    }
                    btn.set_sensitive(true);
                }
            ));
        }
    ));
    group.add(&clear_all_row);

    group
}

fn refresh_storage_summary(
    dialog: &PreferencesDialog,
    summary_row: &adw::ActionRow,
    total_size_bytes: &Rc<Cell<i64>>,
) {
    let Some(client_id) = dialog.client_id() else {
        summary_row.set_subtitle(&gettext("Unavailable"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        #[strong]
        total_size_bytes,
        async move {
            let settings_domain = model::SettingsDomain::new(client_id);
            if let Ok(fast) = settings_domain.get_storage_statistics_fast().await {
                total_size_bytes.set(fast.files_size);
                summary_row
                    .set_subtitle(&format_storage_subtitle(fast.files_size, fast.file_count));
            }

            match settings_domain.get_storage_statistics(50).await {
                Ok(stats) => {
                    total_size_bytes.set(stats.size);
                    summary_row.set_subtitle(&format_storage_subtitle(stats.size, stats.count));
                }
                Err(err) => {
                    log::warn!("Failed to get full storage statistics: {err:?}");
                    if total_size_bytes.get() == 0 {
                        summary_row.set_subtitle(&gettext("Failed to load storage statistics"));
                        dialog.show_error_toast(&gettext("Storage statistics error"), &err);
                    }
                }
            }
        }
    ));
}

fn open_storage_subpage(
    dialog: &PreferencesDialog,
    summary_row: &adw::ActionRow,
    total_size_bytes: &Rc<Cell<i64>>,
) {
    let subpage = adw::PreferencesPage::new();

    let summary_group = adw::PreferencesGroup::builder()
        .title(gettext("Overview"))
        .build();
    let total_row = adw::ActionRow::builder()
        .title(gettext("Total Cached Media"))
        .subtitle(gettext("Calculating…"))
        .build();
    summary_group.add(&total_row);
    subpage.add(&summary_group);

    let category_group = adw::PreferencesGroup::builder()
        .title(gettext("By File Category"))
        .build();
    subpage.add(&category_group);

    let chat_group = adw::PreferencesGroup::builder()
        .title(gettext("By Chat"))
        .build();
    subpage.add(&chat_group);

    let category_rows = ManagedGroupRows::new();
    let chat_rows = ManagedGroupRows::new();
    category_rows.add_status_row(&category_group, &gettext("Loading storage breakdown…"), None);

    dialog.push_preferences_subpage(&gettext("Storage Usage"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        category_rows.clear(&category_group);
        total_row.set_subtitle(&gettext("Unavailable"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        #[weak]
        total_row,
        #[weak]
        category_group,
        #[weak]
        chat_group,
        #[strong]
        total_size_bytes,
        async move {
            match model::SettingsDomain::new(client_id)
                .get_storage_statistics(50)
                .await
            {
                Ok(stats) => {
                    populate_storage_subpage(
                        &dialog,
                        &summary_row,
                        &total_row,
                        &category_group,
                        &chat_group,
                        &total_size_bytes,
                        &category_rows,
                        &chat_rows,
                        &stats,
                    );
                }
                Err(err) => {
                    category_rows.clear(&category_group);
                    total_row.set_subtitle(&gettext("Failed to load"));
                    dialog.show_error_toast(&gettext("Failed to load storage statistics"), &err);
                }
            }
        }
    ));
}

#[allow(clippy::too_many_arguments)]
fn populate_storage_subpage(
    dialog: &PreferencesDialog,
    summary_row: &adw::ActionRow,
    total_row: &adw::ActionRow,
    category_group: &adw::PreferencesGroup,
    chat_group: &adw::PreferencesGroup,
    total_size_bytes: &Rc<Cell<i64>>,
    category_rows: &ManagedGroupRows,
    chat_rows: &ManagedGroupRows,
    stats: &tdlib::types::StorageStatistics,
) {
    total_size_bytes.set(stats.size);
    let summary_text = format_storage_subtitle(stats.size, stats.count);
    summary_row.set_subtitle(&summary_text);
    total_row.set_subtitle(&summary_text);

    category_rows.clear(category_group);
    chat_rows.clear(chat_group);

    for spec in FILE_CATEGORIES {
        let mut size = 0_i64;
        let mut count = 0_i32;
        for chat in &stats.by_chat {
            for entry in &chat.by_file_type {
                if spec.file_types.contains(&entry.file_type) {
                    size = size.saturating_add(entry.size);
                    count = count.saturating_add(entry.count);
                }
            }
        }

        let row = adw::ActionRow::builder()
            .title(gettext(spec.title))
            .subtitle(format_storage_subtitle(size, count))
            .build();

        let clear_btn = gtk::Button::builder()
            .label(gettext("Clear"))
            .valign(gtk::Align::Center)
            .sensitive(size > 0 || count > 0)
            .build();

        let file_types = spec.file_types.to_vec();
        clear_btn.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            summary_row,
            #[weak]
            total_row,
            #[weak]
            category_group,
            #[weak]
            chat_group,
            #[strong]
            total_size_bytes,
            #[strong]
            category_rows,
            #[strong]
            chat_rows,
            move |btn| {
                let Some(client_id) = dialog.client_id() else {
                    return;
                };
                let prev_size = total_size_bytes.get();
                let types_to_clear = file_types.clone();
                btn.set_sensitive(false);

                utils::spawn(glib::clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    summary_row,
                    #[weak]
                    total_row,
                    #[weak]
                    category_group,
                    #[weak]
                    chat_group,
                    #[weak]
                    btn,
                    #[strong]
                    total_size_bytes,
                    #[strong]
                    category_rows,
                    #[strong]
                    chat_rows,
                    async move {
                        match model::SettingsDomain::new(client_id)
                            .clear_storage_file_types(types_to_clear, 50)
                            .await
                        {
                            Ok(new_stats) => {
                                let freed = prev_size.saturating_sub(new_stats.size);
                                populate_storage_subpage(
                                    &dialog,
                                    &summary_row,
                                    &total_row,
                                    &category_group,
                                    &chat_group,
                                    &total_size_bytes,
                                    &category_rows,
                                    &chat_rows,
                                    &new_stats,
                                );
                                let freed_str = glib::format_size(freed as u64);
                                dialog.show_toast(&utils::freplace(
                                    gettext("Freed {size}"),
                                    &[("size", &freed_str)],
                                ));
                            }
                            Err(err) => {
                                btn.set_sensitive(true);
                                dialog.show_error_toast(&gettext("Failed to clear category"), &err);
                            }
                        }
                    }
                ));
            }
        ));

        row.add_suffix(&clear_btn);
        category_rows.add(category_group, &row);
    }

    let mut chats: Vec<&tdlib::types::StorageStatisticsByChat> = stats
        .by_chat
        .iter()
        .filter(|c| c.chat_id != 0 && (c.size > 0 || c.count > 0))
        .collect();
    chats.sort_by_key(|b| std::cmp::Reverse(b.size));

    if chats.is_empty() {
        chat_rows.add_status_row(chat_group, &gettext("No cached chat media"), None);
        return;
    }

    let session_model = dialog.session_model();
    let client_id = dialog.client_id();
    for chat_stat in chats {
        let chat_id = chat_stat.chat_id;
        let chat_title = form_kit::cached_chat_title(session_model.as_ref(), chat_id);

        let row = adw::ActionRow::builder()
            .title(&chat_title)
            .subtitle(format_storage_subtitle(chat_stat.size, chat_stat.count))
            .use_markup(false)
            .build();

        if let Some(cid) = client_id
            .filter(|_| session_model.as_ref().and_then(|m| m.try_chat(chat_id)).is_none())
        {
            let session_weak = session_model.as_ref().map(|s| s.downgrade());
            utils::spawn(glib::clone!(
                #[weak]
                row,
                async move {
                    let session = session_weak.and_then(|w| w.upgrade());
                    let title = form_kit::resolve_chat_title(session.as_ref(), cid, chat_id).await;
                    row.set_title(&title);
                }
            ));
        }

        let clear_btn = gtk::Button::builder()
            .label(gettext("Clear"))
            .valign(gtk::Align::Center)
            .build();

        clear_btn.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            summary_row,
            #[weak]
            total_row,
            #[weak]
            category_group,
            #[weak]
            chat_group,
            #[strong]
            total_size_bytes,
            #[strong]
            category_rows,
            #[strong]
            chat_rows,
            move |btn| {
                let Some(client_id) = dialog.client_id() else {
                    return;
                };
                let prev_size = total_size_bytes.get();
                btn.set_sensitive(false);

                utils::spawn(glib::clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    summary_row,
                    #[weak]
                    total_row,
                    #[weak]
                    category_group,
                    #[weak]
                    chat_group,
                    #[weak]
                    btn,
                    #[strong]
                    total_size_bytes,
                    #[strong]
                    category_rows,
                    #[strong]
                    chat_rows,
                    async move {
                        match model::SettingsDomain::new(client_id)
                            .clear_storage_chat(chat_id, 50)
                            .await
                        {
                            Ok(new_stats) => {
                                let freed = prev_size.saturating_sub(new_stats.size);
                                populate_storage_subpage(
                                    &dialog,
                                    &summary_row,
                                    &total_row,
                                    &category_group,
                                    &chat_group,
                                    &total_size_bytes,
                                    &category_rows,
                                    &chat_rows,
                                    &new_stats,
                                );
                                let freed_str = glib::format_size(freed as u64);
                                dialog.show_toast(&utils::freplace(
                                    gettext("Freed {size}"),
                                    &[("size", &freed_str)],
                                ));
                            }
                            Err(err) => {
                                btn.set_sensitive(true);
                                dialog
                                    .show_error_toast(&gettext("Failed to clear chat cache"), &err);
                            }
                        }
                    }
                ));
            }
        ));

        row.add_suffix(&clear_btn);
        chat_rows.add(chat_group, &row);
    }
}
