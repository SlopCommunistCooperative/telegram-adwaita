mod editor;
mod links;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk::glib::clone;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

use super::form_kit::{self, ManagedGroupRows};
use super::PreferencesDialog;

type FolderSignalList = Rc<
    RefCell<
        Vec<(
            model::ChatList,
            glib::SignalHandlerId,
            glib::SignalHandlerId,
        )>,
    >,
>;

pub(super) fn map_folder_icon(icon_name: &str) -> &'static str {
    match icon_name {
        "Airplane" => "airplane-mode-symbolic",
        "All" => "all-chats-symbolic",
        "Book" => "folder-documents-symbolic",
        "Bots" => "applications-engineering-symbolic",
        "Cat" => "emoji-nature-symbolic",
        "Channels" => "application-rss+xml-symbolic",
        "Crown" => "emblem-important-symbolic",
        "Custom" => "folder-symbolic",
        "Favorite" => "starred-symbolic",
        "Flower" => "emoji-nature-symbolic",
        "Game" => "applications-games-symbolic",
        "Groups" => "system-users-symbolic",
        "Home" => "user-home-symbolic",
        "Light" | "Money" | "Trade" => "emoji-objects-symbolic",
        "Like" | "Love" => "emote-love-symbolic",
        "Mask" => "emoji-people-symbolic",
        "Note" => "accessories-text-editor-symbolic",
        "Palette" => "applications-graphics-symbolic",
        "Party" | "Sport" => "emoji-activities-symbolic",
        "Private" => "avatar-default-symbolic",
        "Setup" => "emblem-system-symbolic",
        "Study" => "applications-science-symbolic",
        "Travel" => "emoji-travel-symbolic",
        "Unmuted" => "audio-volume-high-symbolic",
        "Unread" => "mail-unread-symbolic",
        "Work" => "folder-projects-symbolic",
        _ => "folder-symbolic",
    }
}

fn collect_folders(folder_list: &model::ChatFolderList) -> Vec<(i32, model::ChatList)> {
    let mut folders = Vec::new();
    for idx in 0..folder_list.n_items() {
        let Some(item) = folder_list.item(idx) else {
            continue;
        };
        let Ok(chat_list) = item.downcast::<model::ChatList>() else {
            continue;
        };
        if let tdlib::enums::ChatList::Folder(info) = chat_list.list_type().0 {
            folders.push((info.chat_folder_id, chat_list));
        }
    }
    folders
}

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("folders")
        .title(gettext("Folders"))
        .icon_name("folder-symbolic")
        .build();

    let folders_group = adw::PreferencesGroup::builder()
        .title(gettext("Your Folders"))
        .description(gettext("Organize chats into custom tabs in the sidebar."))
        .build();

    let create_button = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(gettext("Create New Folder"))
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    create_button.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            editor::push_folder_editor_subpage(&dialog, None);
        }
    ));
    folders_group.set_header_suffix(Some(&create_button));
    page.add(&folders_group);

    let actions_group = adw::PreferencesGroup::new();

    let create_row = adw::ActionRow::builder()
        .title(gettext("Create New Folder"))
        .activatable(true)
        .build();
    create_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    create_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    create_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            editor::push_folder_editor_subpage(&dialog, None);
        }
    ));
    actions_group.add(&create_row);

    let join_row = adw::ActionRow::builder()
        .title(gettext("Join Folder by Link"))
        .subtitle(gettext("Add a shared folder from a t.me/addlist link"))
        .activatable(true)
        .build();
    join_row.add_prefix(&gtk::Image::from_icon_name("insert-link-symbolic"));
    join_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    join_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            links::push_join_by_link_subpage(&dialog);
        }
    ));
    actions_group.add(&join_row);

    page.add(&actions_group);

    let recommended_group = adw::PreferencesGroup::builder()
        .title(gettext("Recommended Folders"))
        .description(gettext("Quickly add suggested folders from Telegram."))
        .build();
    page.add(&recommended_group);

    let folder_rows = ManagedGroupRows::new();
    let row_handlers: FolderSignalList = Rc::new(RefCell::new(Vec::new()));
    let rebuild_pending = Rc::new(Cell::new(false));

    populate_folders(dialog, &folders_group, &folder_rows, &row_handlers);

    if let Some(session) = dialog.session_model() {
        let folder_list = session.chat_folder_list();
        let folder_rows_cb = folder_rows.clone();
        let row_handlers_cb = row_handlers.clone();
        let row_handlers_destroy = row_handlers.clone();

        let handler_id = folder_list.connect_items_changed(clone!(
            #[weak]
            dialog,
            #[weak]
            folders_group,
            #[strong]
            rebuild_pending,
            move |_, _, _, _| {
                if rebuild_pending.get() {
                    return;
                }
                rebuild_pending.set(true);
                glib::idle_add_local_once(clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    folders_group,
                    #[strong]
                    folder_rows_cb,
                    #[strong]
                    row_handlers_cb,
                    #[strong]
                    rebuild_pending,
                    move || {
                        rebuild_pending.set(false);
                        populate_folders(
                            &dialog,
                            &folders_group,
                            &folder_rows_cb,
                            &row_handlers_cb,
                        );
                    }
                ));
            }
        ));

        let handler_id = RefCell::new(Some(handler_id));
        page.connect_destroy(clone!(
            #[weak]
            folder_list,
            move |_| {
                if let Some(id) = handler_id.borrow_mut().take() {
                    folder_list.disconnect(id);
                }
                for (chat_list, h1, h2) in row_handlers_destroy.borrow_mut().drain(..) {
                    chat_list.disconnect(h1);
                    chat_list.disconnect(h2);
                }
            }
        ));
    }

    load_recommended_folders(dialog, &recommended_group);

    page
}

fn populate_folders(
    dialog: &PreferencesDialog,
    group: &adw::PreferencesGroup,
    rows: &ManagedGroupRows,
    handlers: &FolderSignalList,
) {
    for (chat_list, h1, h2) in handlers.borrow_mut().drain(..) {
        chat_list.disconnect(h1);
        chat_list.disconnect(h2);
    }
    rows.clear(group);

    let Some(session) = dialog.session_model() else {
        return;
    };

    let folders = collect_folders(&session.chat_folder_list());
    if folders.is_empty() {
        rows.add_status_row(
            group,
            &gettext("No custom folders"),
            Some(&gettext("Create a folder or add a recommended one below.")),
        );
        return;
    }

    let total = folders.len();
    for (idx, (folder_id, chat_list)) in folders.into_iter().enumerate() {
        let title = chat_list.title();
        let icon_name = chat_list.icon();

        let row = adw::ActionRow::builder()
            .title(&title)
            .subtitle(if icon_name.is_empty() {
                gettext("Default")
            } else {
                icon_name.clone()
            })
            .use_markup(false)
            .activatable(true)
            .build();

        let prefix_icon = gtk::Image::from_icon_name(map_folder_icon(&icon_name));
        prefix_icon.set_valign(gtk::Align::Center);
        row.add_prefix(&prefix_icon);

        let h1 = chat_list.connect_title_notify(clone!(
            #[weak]
            row,
            move |cl| {
                row.set_title(&cl.title());
            }
        ));
        let h2 = chat_list.connect_icon_notify(clone!(
            #[weak]
            row,
            #[weak]
            prefix_icon,
            move |cl| {
                let icon = cl.icon();
                prefix_icon.set_icon_name(Some(map_folder_icon(&icon)));
                row.set_subtitle(&if icon.is_empty() {
                    gettext("Default")
                } else {
                    icon
                });
            }
        ));
        handlers.borrow_mut().push((chat_list.clone(), h1, h2));

        let controls = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .valign(gtk::Align::Center)
            .build();

        let up_btn = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(gettext("Move Up"))
            .css_classes(["flat"])
            .sensitive(idx > 0)
            .build();
        up_btn.connect_clicked(clone!(
            #[weak]
            dialog,
            move |btn| {
                reorder_folder(&dialog, folder_id, -1, btn);
            }
        ));

        let down_btn = gtk::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(gettext("Move Down"))
            .css_classes(["flat"])
            .sensitive(idx + 1 < total)
            .build();
        down_btn.connect_clicked(clone!(
            #[weak]
            dialog,
            move |btn| {
                reorder_folder(&dialog, folder_id, 1, btn);
            }
        ));

        let edit_btn = gtk::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text(gettext("Edit Folder"))
            .css_classes(["flat"])
            .build();
        edit_btn.connect_clicked(clone!(
            #[weak]
            dialog,
            move |_| {
                open_folder_editor(&dialog, folder_id);
            }
        ));

        let delete_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(gettext("Delete Folder"))
            .css_classes(["flat", "error"])
            .build();
        delete_btn.connect_clicked(clone!(
            #[weak]
            dialog,
            #[weak]
            chat_list,
            move |_| {
                confirm_delete_folder(&dialog, folder_id, &chat_list.title());
            }
        ));

        controls.append(&up_btn);
        controls.append(&down_btn);
        controls.append(&edit_btn);
        controls.append(&delete_btn);
        row.add_suffix(&controls);

        row.connect_activated(clone!(
            #[weak]
            dialog,
            move |_| {
                open_folder_editor(&dialog, folder_id);
            }
        ));

        rows.add(group, &row);
    }
}

fn reorder_folder(dialog: &PreferencesDialog, folder_id: i32, delta: isize, button: &gtk::Button) {
    let Some(session) = dialog.session_model() else {
        return;
    };
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let folder_list = session.chat_folder_list();
    let main_pos = folder_list.main_chat_list_position();
    let mut ids: Vec<i32> = collect_folders(&folder_list)
        .into_iter()
        .map(|(id, _)| id)
        .collect();

    let Some(idx) = ids.iter().position(|&id| id == folder_id) else {
        return;
    };
    let target = idx as isize + delta;
    if target < 0 || target >= ids.len() as isize {
        return;
    }
    ids.swap(idx, target as usize);

    button.set_sensitive(false);
    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        button,
        async move {
            let res = model::SettingsDomain::new(client_id)
                .reorder_chat_folders(ids, main_pos)
                .await;
            button.set_sensitive(true);
            if let Err(err) = res {
                dialog.show_error_toast(&gettext("Failed to reorder folders"), &err);
            }
        }
    ));
}

fn open_folder_editor(dialog: &PreferencesDialog, folder_id: i32) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    utils::spawn(clone!(
        #[weak]
        dialog,
        async move {
            match model::SettingsDomain::new(client_id)
                .get_chat_folder(folder_id)
                .await
            {
                Ok(folder) => {
                    editor::push_folder_editor_subpage(&dialog, Some((folder_id, folder)));
                }
                Err(err) => {
                    dialog.show_error_toast(&gettext("Failed to load folder"), &err);
                }
            }
        }
    ));
}

fn confirm_delete_folder(dialog: &PreferencesDialog, folder_id: i32, folder_title: &str) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let body = gettext_f(
        "Delete the folder \"{name}\"? Chats inside this folder will not be deleted.",
        &[("name", folder_title)],
    );
    utils::spawn(clone!(
        #[weak]
        dialog,
        async move {
            let confirmed = form_kit::confirm_destructive(
                &dialog,
                &gettext("Delete Folder?"),
                &body,
                &gettext("Delete"),
            )
            .await;
            if !confirmed {
                return;
            }
            match model::SettingsDomain::new(client_id)
                .delete_chat_folder(folder_id, Vec::new())
                .await
            {
                Ok(()) => dialog.show_toast(&gettext("Folder deleted")),
                Err(err) => dialog.show_error_toast(&gettext("Failed to delete folder"), &err),
            }
        }
    ));
}

fn load_recommended_folders(dialog: &PreferencesDialog, group: &adw::PreferencesGroup) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading recommended folders…"))
        .sensitive(false)
        .build();
    let spinner = adw::Spinner::new();
    loading_row.add_suffix(&spinner);
    group.add(&loading_row);

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        group,
        #[weak]
        loading_row,
        async move {
            let res = model::SettingsDomain::new(client_id)
                .get_recommended_chat_folders()
                .await;
            group.remove(&loading_row);

            match res {
                Ok(data) => {
                    if data.chat_folders.is_empty() {
                        let empty_row = adw::ActionRow::builder()
                            .title(gettext("No recommended folders available"))
                            .sensitive(false)
                            .build();
                        group.add(&empty_row);
                        return;
                    }

                    for rec in data.chat_folders {
                        let icon_name = rec
                            .folder
                            .icon
                            .as_ref()
                            .map(|i| i.name.as_str())
                            .unwrap_or("");
                        let row = adw::ActionRow::builder()
                            .title(&rec.folder.name.text.text)
                            .subtitle(&rec.description)
                            .use_markup(false)
                            .build();
                        let icon = gtk::Image::from_icon_name(map_folder_icon(icon_name));
                        icon.set_valign(gtk::Align::Center);
                        row.add_prefix(&icon);

                        let add_btn = gtk::Button::builder()
                            .label(gettext("+ Add"))
                            .valign(gtk::Align::Center)
                            .css_classes(["pill"])
                            .build();
                        let folder = rec.folder;
                        add_btn.connect_clicked(clone!(
                            #[weak]
                            dialog,
                            move |btn| {
                                let Some(cid) = dialog.client_id() else {
                                    return;
                                };
                                btn.set_sensitive(false);
                                let folder_clone = folder.clone();
                                utils::spawn(clone!(
                                    #[weak]
                                    dialog,
                                    #[weak]
                                    btn,
                                    async move {
                                        match model::SettingsDomain::new(cid)
                                            .create_chat_folder(folder_clone)
                                            .await
                                        {
                                            Ok(_) => {
                                                btn.set_label(&gettext("Added"));
                                                dialog.show_toast(&gettext("Folder added"));
                                            }
                                            Err(err) => {
                                                btn.set_sensitive(true);
                                                dialog.show_error_toast(
                                                    &gettext("Failed to add folder"),
                                                    &err,
                                                );
                                            }
                                        }
                                    }
                                ));
                            }
                        ));
                        row.add_suffix(&add_btn);
                        group.add(&row);
                    }
                }
                Err(err) => {
                    log::warn!("get_recommended_chat_folders failed: {err:?}");
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Could not load recommended folders"))
                        .subtitle(&err.message)
                        .use_markup(false)
                        .sensitive(false)
                        .build();
                    group.add(&err_row);
                }
            }
        }
    ));
}
