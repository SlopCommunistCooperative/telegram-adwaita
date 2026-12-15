mod auto_download;
mod storage;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use super::{form_kit, proxy, PreferencesDialog};
use crate::model;
use crate::utils;

const ARCHIVE_RETENTION_OPTIONS_DAYS: &[(i32, &str)] = &[
    (7, "7 Days"),
    (30, "1 Month"),
    (90, "3 Months"),
    (365, "1 Year"),
    (0, "Forever"),
];

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("data")
        .title(gettext("Data"))
        .icon_name("drive-harddisk-symbolic")
        .build();

    page.add(&storage::build_storage_group(dialog));
    page.add(&build_message_archive_group(dialog));
    page.add(&auto_download::build_auto_download_group(dialog));
    page.add(&build_archive_group(dialog));
    page.add(&build_downloads_group(dialog));
    page.add(&proxy::build_proxy_group(dialog));

    page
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
                let settings_domain = model::SettingsDomain::new(client_id);
                if let Ok(Some(val)) = settings_domain
                    .get_option_boolean("can_archive_and_mute_new_chats_from_unknown_users")
                    .await
                {
                    can_archive_unknown.set(val);
                }

                match settings_domain.get_archive_chat_list_settings().await {
                    Ok(settings) => {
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
                    match model::SettingsDomain::new(client_id)
                        .set_archive_chat_list_settings(new_settings.clone())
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
    form_kit::bind_gsettings_switch(&settings, "keep-deleted-messages", &keep_row);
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
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                stats_row,
                #[weak]
                btn,
                async move {
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Clear Local Message Archive?"),
                        &gettext(
                            "All locally archived deleted messages and edit histories for this account will be permanently removed.",
                        ),
                        &gettext("Clear Archive"),
                    )
                    .await;
                    if !confirmed {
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
