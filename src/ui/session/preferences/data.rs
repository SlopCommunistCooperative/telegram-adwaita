use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use super::proxy;
use super::PreferencesDialog;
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

const AUTO_DOWNLOAD_MAX_SIZES_MB: &[i64] = &[1, 5, 10, 25, 50, 100];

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

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("data")
        .title(gettext("Data"))
        .icon_name("drive-harddisk-symbolic")
        .build();

    page.add(&build_storage_group(dialog));
    page.add(&build_message_archive_group(dialog));
    page.add(&build_auto_download_group(dialog));
    page.add(&build_archive_group(dialog));
    page.add(&build_downloads_group(dialog));
    page.add(&proxy::build_proxy_group(dialog));

    page
}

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

fn build_storage_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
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

    // Load fast stats first, then refine with full statistics.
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
                    match tdlib::functions::optimize_storage(
                        size_bytes,
                        ttl_secs,
                        -1,
                        -1,
                        vec![],
                        vec![],
                        vec![],
                        false,
                        50,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::StorageStatistics::StorageStatistics(stats)) => {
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
            let alert = adw::AlertDialog::builder()
                .heading(gettext("Clear All Cache?"))
                .body(gettext(
                    "This will remove all cached media files from local storage. You can re-download them from Telegram whenever needed.",
                ))
                .default_response("cancel")
                .close_response("cancel")
                .build();
            alert.add_response("cancel", &gettext("Cancel"));
            alert.add_response("clear", &gettext("Clear Cache"));
            alert.set_response_appearance("clear", adw::ResponseAppearance::Destructive);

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
                    let response = alert.choose_future(Some(&dialog)).await;
                    if response != "clear" {
                        return;
                    }
                    let Some(client_id) = dialog.client_id() else {
                        return;
                    };
                    let previous_size = total_size_bytes.get();
                    btn.set_sensitive(false);

                    match tdlib::functions::optimize_storage(
                        0,
                        0,
                        0,
                        0,
                        vec![],
                        vec![],
                        vec![],
                        false,
                        0,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::StorageStatistics::StorageStatistics(stats)) => {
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
            if let Ok(tdlib::enums::StorageStatisticsFast::StorageStatisticsFast(fast)) =
                tdlib::functions::get_storage_statistics_fast(client_id).await
            {
                total_size_bytes.set(fast.files_size);
                summary_row
                    .set_subtitle(&format_storage_subtitle(fast.files_size, fast.file_count));
            }

            match tdlib::functions::get_storage_statistics(50, client_id).await {
                Ok(tdlib::enums::StorageStatistics::StorageStatistics(stats)) => {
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

    let category_rows: Rc<RefCell<Vec<glib::WeakRef<adw::ActionRow>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let chat_rows: Rc<RefCell<Vec<glib::WeakRef<adw::ActionRow>>>> =
        Rc::new(RefCell::new(Vec::new()));

    let placeholder = adw::ActionRow::builder()
        .title(gettext("Loading storage breakdown…"))
        .sensitive(false)
        .build();
    category_group.add(&placeholder);
    category_rows.borrow_mut().push(placeholder.downgrade());

    dialog.push_preferences_subpage(&gettext("Storage Usage"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        let drained: Vec<_> = category_rows.borrow_mut().drain(..).collect();
        for weak_row in drained {
            if let Some(row) = weak_row.upgrade() {
                category_group.remove(&row);
            }
        }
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
        #[strong]
        category_rows,
        #[strong]
        chat_rows,
        async move {
            match tdlib::functions::get_storage_statistics(50, client_id).await {
                Ok(tdlib::enums::StorageStatistics::StorageStatistics(stats)) => {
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
                    let drained: Vec<_> = category_rows.borrow_mut().drain(..).collect();
                    for weak_row in drained {
                        if let Some(row) = weak_row.upgrade() {
                            category_group.remove(&row);
                        }
                    }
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
    category_rows: &Rc<RefCell<Vec<glib::WeakRef<adw::ActionRow>>>>,
    chat_rows: &Rc<RefCell<Vec<glib::WeakRef<adw::ActionRow>>>>,
    stats: &tdlib::types::StorageStatistics,
) {
    total_size_bytes.set(stats.size);
    let summary_text = format_storage_subtitle(stats.size, stats.count);
    summary_row.set_subtitle(&summary_text);
    total_row.set_subtitle(&summary_text);

    let drained_cats: Vec<_> = category_rows.borrow_mut().drain(..).collect();
    for weak_row in drained_cats {
        if let Some(row) = weak_row.upgrade() {
            category_group.remove(&row);
        }
    }
    let drained_chats: Vec<_> = chat_rows.borrow_mut().drain(..).collect();
    for weak_row in drained_chats {
        if let Some(row) = weak_row.upgrade() {
            chat_group.remove(&row);
        }
    }

    // Aggregate file type stats across all chats.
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
                        match tdlib::functions::optimize_storage(
                            0,
                            0,
                            0,
                            0,
                            types_to_clear,
                            vec![],
                            vec![],
                            false,
                            50,
                            client_id,
                        )
                        .await
                        {
                            Ok(tdlib::enums::StorageStatistics::StorageStatistics(new_stats)) => {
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
        category_group.add(&row);
        category_rows.borrow_mut().push(row.downgrade());
    }

    // Populate By Chat sorted descending by size.
    let mut chats: Vec<&tdlib::types::StorageStatisticsByChat> = stats
        .by_chat
        .iter()
        .filter(|c| c.chat_id != 0 && (c.size > 0 || c.count > 0))
        .collect();
    chats.sort_by_key(|b| std::cmp::Reverse(b.size));

    if chats.is_empty() {
        let empty_row = adw::ActionRow::builder()
            .title(gettext("No cached chat media"))
            .sensitive(false)
            .build();
        chat_group.add(&empty_row);
        chat_rows.borrow_mut().push(empty_row.downgrade());
        return;
    }

    let session_model = dialog.session_model();
    for chat_stat in chats {
        let chat_id = chat_stat.chat_id;
        let chat_title = session_model
            .as_ref()
            .and_then(|m| m.try_chat(chat_id))
            .map(|c| c.title())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("Chat {chat_id}"));

        let row = adw::ActionRow::builder()
            .title(chat_title)
            .subtitle(format_storage_subtitle(chat_stat.size, chat_stat.count))
            .use_markup(false)
            .build();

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
                        match tdlib::functions::optimize_storage(
                            0,
                            0,
                            0,
                            0,
                            vec![],
                            vec![chat_id],
                            vec![],
                            false,
                            50,
                            client_id,
                        )
                        .await
                        {
                            Ok(tdlib::enums::StorageStatistics::StorageStatistics(new_stats)) => {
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
        chat_group.add(&row);
        chat_rows.borrow_mut().push(row.downgrade());
    }
}

fn nearest_max_size_index(settings: &tdlib::types::AutoDownloadSettings) -> u32 {
    let reference = [
        settings.max_video_file_size,
        settings.max_other_file_size,
        i64::from(settings.max_photo_file_size),
    ]
    .into_iter()
    .filter(|&v| v > 0)
    .max()
    .unwrap_or(10 * MB);

    AUTO_DOWNLOAD_MAX_SIZES_MB
        .iter()
        .enumerate()
        .min_by_key(|&(_, mb)| (mb * MB - reference).abs())
        .map(|(idx, _)| idx as u32)
        .unwrap_or(2)
}

#[derive(Clone)]
struct AutoDownloadControls {
    preset_row: glib::WeakRef<adw::ComboRow>,
    master_row: glib::WeakRef<adw::SwitchRow>,
    photos_row: glib::WeakRef<adw::SwitchRow>,
    videos_row: glib::WeakRef<adw::SwitchRow>,
    files_row: glib::WeakRef<adw::SwitchRow>,
    max_size_row: glib::WeakRef<adw::ComboRow>,
    preload_videos_row: glib::WeakRef<adw::SwitchRow>,
    preload_audio_row: glib::WeakRef<adw::SwitchRow>,
}

impl AutoDownloadControls {
    fn set_controls_sensitive(&self, master_enabled: bool) {
        if let Some(w) = self.photos_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
        if let Some(w) = self.videos_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
        if let Some(w) = self.files_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
        if let Some(w) = self.max_size_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
        if let Some(w) = self.preload_videos_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
        if let Some(w) = self.preload_audio_row.upgrade() {
            w.set_sensitive(master_enabled);
        }
    }

    fn apply_preset_to_ui(&self, s: &tdlib::types::AutoDownloadSettings) {
        if let Some(w) = self.master_row.upgrade() {
            w.set_active(s.is_auto_download_enabled);
        }
        if let Some(w) = self.photos_row.upgrade() {
            w.set_active(s.max_photo_file_size > 0);
        }
        if let Some(w) = self.videos_row.upgrade() {
            w.set_active(s.max_video_file_size > 0);
        }
        if let Some(w) = self.files_row.upgrade() {
            w.set_active(s.max_other_file_size > 0);
        }
        if let Some(w) = self.max_size_row.upgrade() {
            w.set_selected(nearest_max_size_index(s));
        }
        if let Some(w) = self.preload_videos_row.upgrade() {
            w.set_active(s.preload_large_videos);
        }
        if let Some(w) = self.preload_audio_row.upgrade() {
            w.set_active(s.preload_next_audio);
        }
        self.set_controls_sensitive(s.is_auto_download_enabled);
    }

    fn build_settings(
        &self,
        baseline: Option<&tdlib::types::AutoDownloadSettings>,
    ) -> tdlib::types::AutoDownloadSettings {
        let max_idx = self
            .max_size_row
            .upgrade()
            .map(|w| w.selected() as usize)
            .unwrap_or(2);
        let max_mb = AUTO_DOWNLOAD_MAX_SIZES_MB
            .get(max_idx)
            .copied()
            .unwrap_or(10);
        let max_bytes = max_mb * MB;
        let max_photo_bytes = max_bytes.min(i64::from(i32::MAX)) as i32;
        let base = baseline.cloned().unwrap_or_default();

        let is_active = |r: &glib::WeakRef<adw::SwitchRow>| -> bool {
            r.upgrade().is_some_and(|w| w.is_active())
        };

        tdlib::types::AutoDownloadSettings {
            is_auto_download_enabled: is_active(&self.master_row),
            max_photo_file_size: if is_active(&self.photos_row) {
                max_photo_bytes
            } else {
                0
            },
            max_video_file_size: if is_active(&self.videos_row) {
                max_bytes
            } else {
                0
            },
            max_other_file_size: if is_active(&self.files_row) {
                max_bytes
            } else {
                0
            },
            video_upload_bitrate: base.video_upload_bitrate,
            preload_large_videos: is_active(&self.preload_videos_row),
            preload_next_audio: is_active(&self.preload_audio_row),
            preload_stories: base.preload_stories,
            use_less_data_for_calls: base.use_less_data_for_calls,
        }
    }
}

fn build_auto_download_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Automatic Media Download"))
        .build();

    let preset_labels = [
        gettext("Low"),
        gettext("Medium"),
        gettext("High"),
        gettext("Custom"),
    ];
    let preset_refs: Vec<&str> = preset_labels.iter().map(String::as_str).collect();
    let preset_row = adw::ComboRow::builder()
        .title(gettext("Auto-Download Preset"))
        .model(&gtk::StringList::new(&preset_refs))
        .selected(2)
        .sensitive(false)
        .build();

    let master_row = adw::SwitchRow::builder()
        .title(gettext("Auto-Download Media"))
        .sensitive(false)
        .build();
    let photos_row = adw::SwitchRow::builder()
        .title(gettext("Photos"))
        .sensitive(false)
        .build();
    let videos_row = adw::SwitchRow::builder()
        .title(gettext("Videos"))
        .sensitive(false)
        .build();
    let files_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext("Files & Documents")))
        .sensitive(false)
        .build();

    let max_size_labels: Vec<String> = AUTO_DOWNLOAD_MAX_SIZES_MB
        .iter()
        .map(|&mb| format!("{mb} MB"))
        .collect();
    let max_size_refs: Vec<&str> = max_size_labels.iter().map(String::as_str).collect();
    let max_size_row = adw::ComboRow::builder()
        .title(gettext("Max File Size"))
        .model(&gtk::StringList::new(&max_size_refs))
        .selected(2)
        .sensitive(false)
        .build();

    let preload_videos_row = adw::SwitchRow::builder()
        .title(gettext("Preload Large Videos"))
        .sensitive(false)
        .build();
    let preload_audio_row = adw::SwitchRow::builder()
        .title(gettext("Preload Next Audio"))
        .sensitive(false)
        .build();

    group.add(&preset_row);
    group.add(&master_row);
    group.add(&photos_row);
    group.add(&videos_row);
    group.add(&files_row);
    group.add(&max_size_row);
    group.add(&preload_videos_row);
    group.add(&preload_audio_row);

    let controls = AutoDownloadControls {
        preset_row: preset_row.downgrade(),
        master_row: master_row.downgrade(),
        photos_row: photos_row.downgrade(),
        videos_row: videos_row.downgrade(),
        files_row: files_row.downgrade(),
        max_size_row: max_size_row.downgrade(),
        preload_videos_row: preload_videos_row.downgrade(),
        preload_audio_row: preload_audio_row.downgrade(),
    };

    let loading = Rc::new(Cell::new(true));
    let presets_state: Rc<RefCell<Option<tdlib::types::AutoDownloadSettingsPresets>>> =
        Rc::new(RefCell::new(None));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(glib::clone!(
            #[weak]
            dialog,
            #[strong]
            controls,
            #[strong]
            loading,
            #[strong]
            presets_state,
            async move {
                match tdlib::functions::get_auto_download_settings_presets(client_id).await {
                    Ok(tdlib::enums::AutoDownloadSettingsPresets::AutoDownloadSettingsPresets(
                        presets,
                    )) => {
                        loading.set(true);
                        if let Some(w) = controls.preset_row.upgrade() {
                            w.set_selected(2);
                            w.set_sensitive(true);
                        }
                        if let Some(w) = controls.master_row.upgrade() {
                            w.set_sensitive(true);
                        }
                        controls.apply_preset_to_ui(&presets.high);
                        *presets_state.borrow_mut() = Some(presets);
                        loading.set(false);
                    }
                    Err(err) => {
                        dialog.show_error_toast(
                            &gettext("Failed to load auto-download presets"),
                            &err,
                        );
                    }
                }
            }
        ));
    }

    let send_settings = {
        let dialog = dialog.downgrade();
        move |settings_to_apply: tdlib::types::AutoDownloadSettings| {
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                async move {
                    if let Err(err) = tdlib::functions::set_auto_download_settings(
                        settings_to_apply.clone(),
                        tdlib::enums::NetworkType::WiFi,
                        client_id,
                    )
                    .await
                    {
                        dialog.show_error_toast(
                            &gettext("Failed to update Wi-Fi auto-download settings"),
                            &err,
                        );
                        return;
                    }
                    if let Err(err) = tdlib::functions::set_auto_download_settings(
                        settings_to_apply,
                        tdlib::enums::NetworkType::Other,
                        client_id,
                    )
                    .await
                    {
                        dialog.show_error_toast(
                            &gettext("Failed to update auto-download settings"),
                            &err,
                        );
                    }
                }
            ));
        }
    };

    preset_row.connect_selected_notify({
        let controls = controls.clone();
        let loading = loading.clone();
        let presets_state = presets_state.clone();
        let send_settings = send_settings.clone();
        move |row| {
            if loading.get() {
                return;
            }
            let borrowed = presets_state.borrow();
            let Some(presets) = borrowed.as_ref() else {
                return;
            };
            let settings_to_apply = match row.selected() {
                0 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.low);
                    loading.set(false);
                    presets.low.clone()
                }
                1 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.medium);
                    loading.set(false);
                    presets.medium.clone()
                }
                2 => {
                    loading.set(true);
                    controls.apply_preset_to_ui(&presets.high);
                    loading.set(false);
                    presets.high.clone()
                }
                _ => controls.build_settings(Some(&presets.high)),
            };
            send_settings(settings_to_apply);
        }
    });

    let on_custom_change = {
        let controls = controls.clone();
        let loading = loading.clone();
        let presets_state = presets_state.clone();
        let send_settings = send_settings;
        move || {
            if loading.get() {
                return;
            }
            loading.set(true);
            if let Some(w) = controls.preset_row.upgrade() {
                w.set_selected(3);
            }
            let master_active = controls.master_row.upgrade().is_some_and(|w| w.is_active());
            controls.set_controls_sensitive(master_active);
            loading.set(false);

            let borrowed = presets_state.borrow();
            let baseline = borrowed.as_ref().map(|p| &p.high);
            let settings_to_apply = controls.build_settings(baseline);
            send_settings(settings_to_apply);
        }
    };

    for switch in [
        &master_row,
        &photos_row,
        &videos_row,
        &files_row,
        &preload_videos_row,
        &preload_audio_row,
    ] {
        let cb = on_custom_change.clone();
        switch.connect_active_notify(move |_| cb());
    }

    max_size_row.connect_selected_notify(move |_| on_custom_change());

    group
}

fn build_archive_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Archive & Mute")))
        .build();

    let archive_non_contacts_row = adw::SwitchRow::builder()
        .title(gettext("Archive and Mute New Chats from Non-Contacts"))
        .sensitive(false)
        .build();
    let keep_unmuted_row = adw::SwitchRow::builder()
        .title(gettext("Keep Unmuted Chats Archived"))
        .sensitive(false)
        .build();
    let keep_folders_row = adw::SwitchRow::builder()
        .title(gettext("Keep Chats from Folders Archived"))
        .sensitive(false)
        .build();

    group.add(&archive_non_contacts_row);
    group.add(&keep_unmuted_row);
    group.add(&keep_folders_row);

    let loading = Rc::new(Cell::new(true));
    let can_archive_unknown = Rc::new(Cell::new(true));
    let last_settings = Rc::new(RefCell::new(
        tdlib::types::ArchiveChatListSettings::default(),
    ));

    let apply_archive_to_ui = {
        let archive_non_contacts_row = archive_non_contacts_row.downgrade();
        let keep_unmuted_row = keep_unmuted_row.downgrade();
        let keep_folders_row = keep_folders_row.downgrade();
        let loading = loading.clone();
        let can_archive_unknown = can_archive_unknown.clone();
        move |s: &tdlib::types::ArchiveChatListSettings| {
            loading.set(true);
            if let Some(w) = archive_non_contacts_row.upgrade() {
                w.set_active(s.archive_and_mute_new_chats_from_unknown_users);
                w.set_sensitive(
                    can_archive_unknown.get() || s.archive_and_mute_new_chats_from_unknown_users,
                );
            }
            if let Some(w) = keep_unmuted_row.upgrade() {
                w.set_active(s.keep_unmuted_chats_archived);
                w.set_sensitive(true);
            }
            if let Some(w) = keep_folders_row.upgrade() {
                w.set_active(s.keep_chats_from_folders_archived);
                w.set_sensitive(!s.keep_unmuted_chats_archived);
            }
            loading.set(false);
        }
    };

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(glib::clone!(
            #[weak]
            dialog,
            #[strong]
            last_settings,
            #[strong]
            can_archive_unknown,
            #[strong]
            apply_archive_to_ui,
            async move {
                if let Ok(tdlib::enums::OptionValue::Boolean(opt)) = tdlib::functions::get_option(
                    "can_archive_and_mute_new_chats_from_unknown_users".to_string(),
                    client_id,
                )
                .await
                {
                    can_archive_unknown.set(opt.value);
                }

                match tdlib::functions::get_archive_chat_list_settings(client_id).await {
                    Ok(tdlib::enums::ArchiveChatListSettings::ArchiveChatListSettings(
                        settings,
                    )) => {
                        *last_settings.borrow_mut() = settings.clone();
                        apply_archive_to_ui(&settings);
                    }
                    Err(err) => {
                        dialog.show_error_toast(&gettext("Failed to load archive settings"), &err);
                    }
                }
            }
        ));
    }

    let on_archive_change = {
        let dialog = dialog.downgrade();
        let archive_non_contacts_row = archive_non_contacts_row.downgrade();
        let keep_unmuted_row = keep_unmuted_row.downgrade();
        let keep_folders_row = keep_folders_row.downgrade();
        let loading = loading.clone();
        let last_settings = last_settings.clone();
        let apply_archive_to_ui = apply_archive_to_ui;
        move || {
            if loading.get() {
                return;
            }
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let (Some(archive_row), Some(unmuted_row), Some(folders_row)) = (
                archive_non_contacts_row.upgrade(),
                keep_unmuted_row.upgrade(),
                keep_folders_row.upgrade(),
            ) else {
                return;
            };

            let new_settings = tdlib::types::ArchiveChatListSettings {
                archive_and_mute_new_chats_from_unknown_users: archive_row.is_active(),
                keep_unmuted_chats_archived: unmuted_row.is_active(),
                keep_chats_from_folders_archived: folders_row.is_active(),
            };
            folders_row.set_sensitive(!new_settings.keep_unmuted_chats_archived);

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[strong]
                last_settings,
                #[strong]
                apply_archive_to_ui,
                async move {
                    match tdlib::functions::set_archive_chat_list_settings(
                        new_settings.clone(),
                        client_id,
                    )
                    .await
                    {
                        Ok(()) => {
                            *last_settings.borrow_mut() = new_settings;
                        }
                        Err(err) => {
                            let prev = last_settings.borrow().clone();
                            apply_archive_to_ui(&prev);
                            dialog.show_error_toast(
                                &gettext("Failed to update archive settings"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    };

    for switch in [
        &archive_non_contacts_row,
        &keep_unmuted_row,
        &keep_folders_row,
    ] {
        let cb = on_archive_change.clone();
        switch.connect_active_notify(move |_| cb());
    }

    group
}

fn build_downloads_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Downloads"))
        .build();

    let settings = dialog.settings();
    let current_dir = settings.string("download-directory");

    let folder_row = adw::ActionRow::builder()
        .title(gettext("Download Folder"))
        .subtitle(if current_dir.is_empty() {
            gettext("System Default")
        } else {
            current_dir.to_string()
        })
        .subtitle_lines(1)
        .use_markup(false)
        .build();

    let choose_btn = gtk::Button::builder()
        .label(gettext("Choose…"))
        .valign(gtk::Align::Center)
        .build();
    let reset_btn = gtk::Button::builder()
        .label(gettext("Reset"))
        .valign(gtk::Align::Center)
        .sensitive(!current_dir.is_empty())
        .build();

    choose_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        folder_row,
        #[weak]
        reset_btn,
        #[strong]
        settings,
        move |_| {
            let file_dialog = gtk::FileDialog::builder()
                .title(gettext("Select Download Folder"))
                .modal(true)
                .build();

            let existing = settings.string("download-directory");
            if !existing.is_empty() {
                let initial = gio::File::for_path(existing.as_str());
                file_dialog.set_initial_folder(Some(&initial));
            }

            let parent = dialog.root().and_downcast::<gtk::Window>();
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                folder_row,
                #[weak]
                reset_btn,
                #[strong]
                settings,
                async move {
                    if let Ok(folder) = file_dialog.select_folder_future(parent.as_ref()).await {
                        if let Some(path) = folder.path() {
                            let path_str = path.to_string_lossy().to_string();
                            if let Err(err) = settings.set_string("download-directory", &path_str) {
                                log::warn!("Failed to persist download-directory: {err}");
                                dialog.show_toast(&gettext("Failed to save download folder"));
                                return;
                            }
                            folder_row.set_subtitle(&path_str);
                            reset_btn.set_sensitive(true);
                        }
                    }
                }
            ));
        }
    ));

    reset_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        folder_row,
        #[strong]
        settings,
        move |btn| {
            if let Err(err) = settings.set_string("download-directory", "") {
                log::warn!("Failed to reset download-directory: {err}");
                dialog.show_toast(&gettext("Failed to reset download folder"));
                return;
            }
            folder_row.set_subtitle(&gettext("System Default"));
            btn.set_sensitive(false);
        }
    ));

    folder_row.add_suffix(&choose_btn);
    folder_row.add_suffix(&reset_btn);
    group.add(&folder_row);

    group
}

const ARCHIVE_RETENTION_OPTIONS_DAYS: &[(i32, &str)] = &[
    (7, "7 Days"),
    (30, "1 Month"),
    (90, "3 Months"),
    (365, "1 Year"),
    (0, "Forever"),
];

fn format_message_archive_stats(stats: crate::model::ArchiveStatistics) -> String {
    let size = glib::format_size(stats.size);
    crate::gettext_fmt!(
        "{} messages · {} deleted · {} edits · {}",
        stats.messages,
        stats.deleted_messages,
        stats.edits,
        size
    )
}

fn build_message_archive_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Local Message Archive"))
        .description(gettext(
            "Optionally keep a local SQLite copy of seen messages to preserve remotely deleted messages and edit history (secret and disappearing messages are never archived).",
        ))
        .build();

    let settings = dialog.settings();

    let keep_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext(
            "Keep Deleted Messages & Edit History",
        )))
        .build();
    settings
        .bind("keep-deleted-messages", &keep_row, "active")
        .build();
    group.add(&keep_row);

    let retention_labels: Vec<String> = ARCHIVE_RETENTION_OPTIONS_DAYS
        .iter()
        .map(|&(_, label)| gettext(label))
        .collect();
    let retention_refs: Vec<&str> = retention_labels.iter().map(String::as_str).collect();
    let retention_row = adw::ComboRow::builder()
        .title(gettext("Keep Archived Messages For"))
        .model(&gtk::StringList::new(&retention_refs))
        .build();
    let current_days = settings.int("message-archive-retention-days");
    let initial_idx = ARCHIVE_RETENTION_OPTIONS_DAYS
        .iter()
        .position(|&(d, _)| d == current_days)
        .unwrap_or(2);
    retention_row.set_selected(initial_idx as u32);
    retention_row.connect_selected_notify(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        settings,
        move |row| {
            if let Some(&(days, _)) = ARCHIVE_RETENTION_OPTIONS_DAYS.get(row.selected() as usize) {
                if let Err(err) = settings.set_int("message-archive-retention-days", days) {
                    log::warn!("Failed to persist message-archive-retention-days: {err}");
                } else if days > 0 {
                    if let Some(session) = dialog.session().model() {
                        session.message_archive().prune(days as u32);
                    }
                }
            }
        }
    ));
    group.add(&retention_row);

    let stats_row = adw::ActionRow::builder()
        .title(gettext("Archive Database"))
        .subtitle(gettext("Calculating…"))
        .build();
    let clear_btn = gtk::Button::builder()
        .label(gettext("Clear"))
        .valign(gtk::Align::Center)
        .css_classes(["destructive-action"])
        .build();
    stats_row.add_suffix(&clear_btn);
    group.add(&stats_row);

    if let Some(session) = dialog.session().model() {
        let archive = session.message_archive();
        utils::spawn(glib::clone!(
            #[weak]
            stats_row,
            async move {
                let stats = archive.statistics().await;
                stats_row.set_subtitle(&format_message_archive_stats(stats));
            }
        ));
    } else {
        stats_row.set_subtitle(&gettext("Unavailable"));
        clear_btn.set_sensitive(false);
    }

    clear_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        stats_row,
        move |btn| {
            let Some(session) = dialog.session().model() else {
                return;
            };
            let archive = session.message_archive();
            let alert = adw::AlertDialog::builder()
                .heading(gettext("Clear Local Message Archive?"))
                .body(gettext(
                    "All locally archived deleted messages and edit histories for this account will be permanently removed.",
                ))
                .build();
            alert.add_responses(&[
                ("cancel", &gettext("Cancel")),
                ("clear", &gettext("Clear Archive")),
            ]);
            alert.set_default_response(Some("cancel"));
            alert.set_close_response("cancel");
            alert.set_response_appearance("clear", adw::ResponseAppearance::Destructive);

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                stats_row,
                #[weak]
                btn,
                async move {
                    if alert.choose_future(Some(&dialog)).await != "clear" {
                        return;
                    }
                    btn.set_sensitive(false);
                    archive.clear().await;
                    let stats = archive.statistics().await;
                    stats_row.set_subtitle(&format_message_archive_stats(stats));
                    btn.set_sensitive(true);
                    dialog.show_toast(&gettext("Local message archive cleared"));
                }
            ));
        }
    ));

    group
}
