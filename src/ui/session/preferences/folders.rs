use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk::glib::clone;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

use super::PreferencesDialog;

const FOLDER_ICONS: &[&str] = &[
    "All", "Unread", "Unmuted", "Bots", "Channels", "Groups", "Private", "Custom", "Setup", "Cat",
    "Crown", "Favorite", "Flower", "Game", "Home", "Love", "Mask", "Party", "Sport", "Study",
    "Trade", "Travel", "Work",
];

type FolderSignalList = Rc<
    RefCell<
        Vec<(
            model::ChatList,
            glib::SignalHandlerId,
            glib::SignalHandlerId,
        )>,
    >,
>;
type WeakWidgetList = Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>;

fn clear_group_rows(group: &adw::PreferencesGroup, rows: &WeakWidgetList) {
    let drained: Vec<_> = rows.borrow_mut().drain(..).collect();
    for row in drained {
        if let Some(widget) = row.upgrade() {
            group.remove(&widget);
        }
    }
}

fn push_weak_row(rows: &WeakWidgetList, widget: &impl IsA<gtk::Widget>) {
    rows.borrow_mut()
        .push(widget.upcast_ref::<gtk::Widget>().downgrade());
}

fn map_folder_icon(icon_name: &str) -> &'static str {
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

fn make_chat_avatar(
    session: &model::ClientStateSession,
    chat_id: i64,
    fallback_title: &str,
) -> ui::Avatar {
    let avatar = ui::Avatar::new();
    avatar.set_size(32);
    avatar.set_valign(gtk::Align::Center);
    if let Some(chat) = session.try_chat(chat_id) {
        avatar.set_item(Some(chat.upcast()));
    } else {
        avatar.set_custom_text(Some(fallback_title));
    }
    avatar
}

fn resolve_chat_title_async(
    session: &model::ClientStateSession,
    chat_id: i64,
    client_id: i32,
    row: &adw::ActionRow,
    avatar: &ui::Avatar,
) {
    if session.try_chat(chat_id).is_some() {
        return;
    }

    utils::spawn(clone!(
        #[weak]
        session,
        #[weak]
        row,
        #[weak]
        avatar,
        async move {
            if let Ok(tdlib::enums::Chat::Chat(chat)) =
                tdlib::functions::get_chat(chat_id, client_id).await
            {
                if let Some(model_chat) = session.try_chat(chat_id) {
                    row.set_title(&model_chat.title());
                    avatar.set_item(Some(model_chat.upcast()));
                } else {
                    row.set_title(&chat.title);
                    avatar.set_custom_text(Some(&chat.title));
                }
            }
        }
    ));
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
            push_folder_editor_subpage(&dialog, None);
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
            push_folder_editor_subpage(&dialog, None);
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
            push_join_by_link_subpage(&dialog);
        }
    ));
    actions_group.add(&join_row);

    page.add(&actions_group);

    let recommended_group = adw::PreferencesGroup::builder()
        .title(gettext("Recommended Folders"))
        .description(gettext("Quickly add suggested folders from Telegram."))
        .build();
    page.add(&recommended_group);

    let folder_rows: WeakWidgetList = Rc::new(RefCell::new(Vec::new()));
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
    rows: &WeakWidgetList,
    handlers: &FolderSignalList,
) {
    for (chat_list, h1, h2) in handlers.borrow_mut().drain(..) {
        chat_list.disconnect(h1);
        chat_list.disconnect(h2);
    }
    clear_group_rows(group, rows);

    let Some(session) = dialog.session_model() else {
        return;
    };

    let folders = collect_folders(&session.chat_folder_list());
    if folders.is_empty() {
        let empty_row = adw::ActionRow::builder()
            .title(gettext("No custom folders"))
            .subtitle(gettext("Create a folder or add a recommended one below."))
            .sensitive(false)
            .build();
        group.add(&empty_row);
        push_weak_row(rows, &empty_row);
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

        group.add(&row);
        push_weak_row(rows, &row);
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
            let res = tdlib::functions::reorder_chat_folders(ids, main_pos, client_id).await;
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
            match tdlib::functions::get_chat_folder(folder_id, client_id).await {
                Ok(tdlib::enums::ChatFolder::ChatFolder(folder)) => {
                    push_folder_editor_subpage(&dialog, Some((folder_id, folder)));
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

    let alert = adw::AlertDialog::builder()
        .heading(gettext("Delete Folder?"))
        .body(gettext_f(
            "Delete the folder \"{name}\"? Chats inside this folder will not be deleted.",
            &[("name", folder_title)],
        ))
        .default_response("cancel")
        .close_response("cancel")
        .build();
    alert.add_response("cancel", &gettext("Cancel"));
    alert.add_response("delete", &gettext("Delete"));
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

    alert.connect_response(
        None,
        clone!(
            #[weak]
            dialog,
            move |_, response| {
                if response == "delete" {
                    utils::spawn(clone!(
                        #[weak]
                        dialog,
                        async move {
                            match tdlib::functions::delete_chat_folder(
                                folder_id,
                                Vec::new(),
                                client_id,
                            )
                            .await
                            {
                                Ok(()) => dialog.show_toast(&gettext("Folder deleted")),
                                Err(err) => dialog
                                    .show_error_toast(&gettext("Failed to delete folder"), &err),
                            }
                        }
                    ));
                }
            }
        ),
    );
    alert.present(Some(dialog));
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
            let res = tdlib::functions::get_recommended_chat_folders(client_id).await;
            group.remove(&loading_row);

            match res {
                Ok(tdlib::enums::RecommendedChatFolders::RecommendedChatFolders(data)) => {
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
                                        match tdlib::functions::create_chat_folder(
                                            folder_clone,
                                            cid,
                                        )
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

fn push_join_by_link_subpage(dialog: &PreferencesDialog) {
    let page = adw::PreferencesPage::new();

    let input_group = adw::PreferencesGroup::builder()
        .title(gettext("Folder Invite Link"))
        .description(gettext(
            "Paste a Telegram folder link (t.me/addlist/…) to preview and add it.",
        ))
        .build();

    let link_entry = adw::EntryRow::builder()
        .title(gettext("Invite Link"))
        .build();
    input_group.add(&link_entry);

    let check_row = adw::PreferencesRow::builder().activatable(false).build();
    let check_btn = gtk::Button::builder()
        .label(gettext("Check Link"))
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    link_entry.connect_entry_activated(clone!(
        #[weak]
        check_btn,
        move |_| {
            if check_btn.is_sensitive() {
                check_btn.emit_clicked();
            }
        }
    ));
    check_row.set_child(Some(&check_btn));
    input_group.add(&check_row);

    page.add(&input_group);

    let preview_group = adw::PreferencesGroup::builder()
        .title(gettext("Folder Preview"))
        .visible(false)
        .build();
    page.add(&preview_group);

    let preview_rows: WeakWidgetList = Rc::new(RefCell::new(Vec::new()));

    check_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        link_entry,
        #[weak]
        preview_group,
        #[strong]
        preview_rows,
        move |btn| {
            let link = link_entry.text().trim().to_string();
            if link.is_empty() {
                dialog.show_toast(&gettext("Enter a folder invite link"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };

            btn.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                btn,
                #[weak]
                preview_group,
                #[strong]
                preview_rows,
                async move {
                    let res =
                        tdlib::functions::check_chat_folder_invite_link(link.clone(), client_id)
                            .await;
                    btn.set_sensitive(true);

                    clear_group_rows(&preview_group, &preview_rows);

                    match res {
                        Ok(tdlib::enums::ChatFolderInviteLinkInfo::ChatFolderInviteLinkInfo(
                            info,
                        )) => {
                            preview_group.set_visible(true);
                            let folder_title = info.chat_folder_info.name.text.text.clone();
                            let icon_name = info.chat_folder_info.icon.name.clone();
                            let is_existing = info.chat_folder_info.id != 0;

                            let header_row = adw::ActionRow::builder()
                                .title(&folder_title)
                                .subtitle(if is_existing {
                                    gettext("Updates an existing folder in your account")
                                } else {
                                    gettext("New chat folder")
                                })
                                .use_markup(false)
                                .build();
                            let icon = gtk::Image::from_icon_name(map_folder_icon(&icon_name));
                            icon.set_valign(gtk::Align::Center);
                            header_row.add_prefix(&icon);
                            preview_group.add(&header_row);
                            push_weak_row(&preview_rows, &header_row);

                            let selected_chats: Rc<RefCell<HashSet<i64>>> = Rc::new(RefCell::new(
                                info.missing_chat_ids.iter().copied().collect(),
                            ));

                            if let Some(session) = dialog.session_model() {
                                for chat_id in &info.missing_chat_ids {
                                    let cid = *chat_id;
                                    let fallback = format!("Chat {cid}");
                                    let title = session
                                        .try_chat(cid)
                                        .map(|c| c.title())
                                        .unwrap_or_else(|| fallback.clone());
                                    let row = adw::ActionRow::builder()
                                        .title(&title)
                                        .subtitle(gettext("Will be joined and added"))
                                        .use_markup(false)
                                        .build();
                                    let avatar = make_chat_avatar(&session, cid, &title);
                                    row.add_prefix(&avatar);

                                    let check = gtk::CheckButton::builder()
                                        .active(true)
                                        .valign(gtk::Align::Center)
                                        .build();
                                    check.connect_toggled(clone!(
                                        #[strong]
                                        selected_chats,
                                        move |cb| {
                                            let mut set = selected_chats.borrow_mut();
                                            if cb.is_active() {
                                                set.insert(cid);
                                            } else {
                                                set.remove(&cid);
                                            }
                                        }
                                    ));
                                    row.add_suffix(&check);
                                    row.set_activatable_widget(Some(&check));
                                    resolve_chat_title_async(
                                        &session, cid, client_id, &row, &avatar,
                                    );

                                    preview_group.add(&row);
                                    push_weak_row(&preview_rows, &row);
                                }

                                for chat_id in &info.added_chat_ids {
                                    let cid = *chat_id;
                                    let fallback = format!("Chat {cid}");
                                    let title = session
                                        .try_chat(cid)
                                        .map(|c| c.title())
                                        .unwrap_or_else(|| fallback.clone());
                                    let row = adw::ActionRow::builder()
                                        .title(&title)
                                        .subtitle(gettext("Already in folder"))
                                        .use_markup(false)
                                        .sensitive(false)
                                        .build();
                                    let avatar = make_chat_avatar(&session, cid, &title);
                                    row.add_prefix(&avatar);
                                    resolve_chat_title_async(
                                        &session, cid, client_id, &row, &avatar,
                                    );

                                    preview_group.add(&row);
                                    push_weak_row(&preview_rows, &row);
                                }
                            }

                            let add_row = adw::PreferencesRow::builder().activatable(false).build();
                            let add_btn = gtk::Button::builder()
                                .label(if is_existing {
                                    gettext("Update Folder")
                                } else {
                                    gettext("Add Folder")
                                })
                                .css_classes(["suggested-action", "pill"])
                                .halign(gtk::Align::Center)
                                .margin_top(6)
                                .margin_bottom(6)
                                .build();
                            add_btn.connect_clicked(clone!(
                                #[weak]
                                dialog,
                                #[strong]
                                selected_chats,
                                move |btn| {
                                    let Some(cid) = dialog.client_id() else {
                                        return;
                                    };
                                    let chat_ids: Vec<i64> =
                                        selected_chats.borrow().iter().copied().collect();
                                    let link_str = link.clone();
                                    btn.set_sensitive(false);
                                    utils::spawn(clone!(
                                        #[weak]
                                        dialog,
                                        #[weak]
                                        btn,
                                        async move {
                                            match tdlib::functions::add_chat_folder_by_invite_link(
                                                link_str, chat_ids, cid,
                                            )
                                            .await
                                            {
                                                Ok(()) => {
                                                    dialog.show_toast(&gettext("Folder added"));
                                                    dialog.pop_subpage();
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
                            add_row.set_child(Some(&add_btn));
                            preview_group.add(&add_row);
                            push_weak_row(&preview_rows, &add_row);
                        }
                        Err(err) => {
                            preview_group.set_visible(false);
                            dialog.show_error_toast(&gettext("Invalid invite link"), &err);
                        }
                    }
                }
            ));
        }
    ));

    dialog.push_preferences_subpage(&gettext("Join Folder by Link"), &page);
}

fn push_folder_editor_subpage(
    dialog: &PreferencesDialog,
    existing: Option<(i32, tdlib::types::ChatFolder)>,
) {
    let is_edit = existing.is_some();
    let folder_id = existing.as_ref().map(|(id, _)| *id);
    let initial = existing.map(|(_, f)| f).unwrap_or_default();

    let page_title = if is_edit {
        gettext("Edit Folder")
    } else {
        gettext("New Folder")
    };

    let page = adw::PreferencesPage::new();

    // General group: Name & Icon
    let general_group = adw::PreferencesGroup::builder()
        .title(gettext("General"))
        .build();

    let name_entry = adw::EntryRow::builder()
        .title(gettext("Folder Name"))
        .text(&initial.name.text.text)
        .build();
    name_entry.connect_changed(|entry| {
        entry.remove_css_class("error");
    });
    general_group.add(&name_entry);

    let mut icon_choices: Vec<String> = FOLDER_ICONS.iter().map(|s| (*s).to_string()).collect();
    let current_icon = initial
        .icon
        .as_ref()
        .map(|i| i.name.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Custom");
    if !icon_choices.iter().any(|s| s == current_icon) {
        icon_choices.push(current_icon.to_string());
    }
    let icon_refs: Vec<&str> = icon_choices.iter().map(String::as_str).collect();
    let icon_model = gtk::StringList::new(&icon_refs);
    let selected_icon_idx = icon_choices
        .iter()
        .position(|s| s == current_icon)
        .unwrap_or(0) as u32;

    let icon_row = adw::ComboRow::builder()
        .title(gettext("Icon"))
        .model(&icon_model)
        .selected(selected_icon_idx)
        .build();
    let icon_preview = gtk::Image::from_icon_name(map_folder_icon(current_icon));
    icon_preview.set_valign(gtk::Align::Center);
    icon_row.add_prefix(&icon_preview);
    let icon_choices_clone = icon_choices.clone();
    icon_row.connect_selected_notify(clone!(
        #[weak]
        icon_preview,
        move |row| {
            let idx = row.selected() as usize;
            if let Some(name) = icon_choices_clone.get(idx) {
                icon_preview.set_icon_name(Some(map_folder_icon(name)));
            }
        }
    ));
    general_group.add(&icon_row);
    page.add(&general_group);

    // Included Chat Types group
    let included_types_group = adw::PreferencesGroup::builder()
        .title(gettext("Included Chat Types"))
        .build();
    let include_contacts = adw::SwitchRow::builder()
        .title(gettext("Contacts"))
        .active(initial.include_contacts)
        .build();
    let include_non_contacts = adw::SwitchRow::builder()
        .title(gettext("Non-Contacts"))
        .active(initial.include_non_contacts)
        .build();
    let include_groups = adw::SwitchRow::builder()
        .title(gettext("Groups"))
        .active(initial.include_groups)
        .build();
    let include_channels = adw::SwitchRow::builder()
        .title(gettext("Channels"))
        .active(initial.include_channels)
        .build();
    let include_bots = adw::SwitchRow::builder()
        .title(gettext("Bots"))
        .active(initial.include_bots)
        .build();
    included_types_group.add(&include_contacts);
    included_types_group.add(&include_non_contacts);
    included_types_group.add(&include_groups);
    included_types_group.add(&include_channels);
    included_types_group.add(&include_bots);
    page.add(&included_types_group);

    // Excluded Chat Types group
    let excluded_types_group = adw::PreferencesGroup::builder()
        .title(gettext("Excluded Chat Types"))
        .build();
    let exclude_muted = adw::SwitchRow::builder()
        .title(gettext("Muted"))
        .active(initial.exclude_muted)
        .build();
    let exclude_read = adw::SwitchRow::builder()
        .title(gettext("Read"))
        .active(initial.exclude_read)
        .build();
    let exclude_archived = adw::SwitchRow::builder()
        .title(gettext("Archived"))
        .active(initial.exclude_archived)
        .build();
    excluded_types_group.add(&exclude_muted);
    excluded_types_group.add(&exclude_read);
    excluded_types_group.add(&exclude_archived);
    page.add(&excluded_types_group);

    // Included & Excluded Specific Chats
    let included_ids = Rc::new(RefCell::new(initial.included_chat_ids.clone()));
    let excluded_ids = Rc::new(RefCell::new(initial.excluded_chat_ids.clone()));

    let included_chats_group = adw::PreferencesGroup::builder()
        .title(gettext("Included Chats"))
        .description(gettext("Always include these specific chats."))
        .build();
    let excluded_chats_group = adw::PreferencesGroup::builder()
        .title(gettext("Excluded Chats"))
        .description(gettext("Never include these specific chats."))
        .build();

    let specific_lists = Rc::new(SpecificChatLists {
        included_group: included_chats_group.downgrade(),
        excluded_group: excluded_chats_group.downgrade(),
        included_rows: Rc::new(RefCell::new(Vec::new())),
        excluded_rows: Rc::new(RefCell::new(Vec::new())),
        included_ids: included_ids.clone(),
        excluded_ids: excluded_ids.clone(),
    });
    specific_lists.rebuild_all(dialog);

    page.add(&included_chats_group);
    page.add(&excluded_chats_group);

    // Shareable Invite Links group (Edit mode only)
    if let Some(fid) = folder_id {
        let links_group = adw::PreferencesGroup::builder()
            .title(gettext("Shareable Invite Links"))
            .description(gettext(
                "Create invite links to share this folder. Only folders with specific included chats can be shared.",
            ))
            .build();
        let link_name_entry = adw::EntryRow::builder()
            .title(gettext("New Link Name (Optional)"))
            .build();
        links_group.add(&link_name_entry);

        let create_link_row = adw::ActionRow::builder()
            .title(gettext("Create Invite Link"))
            .activatable(true)
            .build();
        create_link_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));

        let links_rows: WeakWidgetList = Rc::new(RefCell::new(Vec::new()));

        create_link_row.connect_activated(clone!(
            #[weak]
            dialog,
            #[weak]
            links_group,
            #[weak]
            link_name_entry,
            #[strong]
            included_ids,
            #[strong]
            links_rows,
            move |row| {
                let Some(client_id) = dialog.client_id() else {
                    return;
                };
                let link_name = link_name_entry.text().trim().to_string();
                let fallback_ids = included_ids.borrow().clone();
                row.set_sensitive(false);

                utils::spawn(clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    links_group,
                    #[weak]
                    link_name_entry,
                    #[weak]
                    row,
                    #[strong]
                    links_rows,
                    async move {
                        let chat_ids =
                            match tdlib::functions::get_chats_for_chat_folder_invite_link(
                                fid, client_id,
                            )
                            .await
                            {
                                Ok(tdlib::enums::Chats::Chats(chats))
                                    if !chats.chat_ids.is_empty() =>
                                {
                                    chats.chat_ids
                                }
                                _ => fallback_ids,
                            };

                        let res = tdlib::functions::create_chat_folder_invite_link(
                            fid, link_name, chat_ids, client_id,
                        )
                        .await;
                        row.set_sensitive(true);

                        match res {
                            Ok(tdlib::enums::ChatFolderInviteLink::ChatFolderInviteLink(link)) => {
                                link_name_entry.set_text("");
                                dialog.clipboard().set_text(&link.invite_link);
                                dialog.show_toast(&gettext("Invite link created and copied"));
                                load_invite_links(&dialog, &links_group, &links_rows, fid);
                            }
                            Err(err) => {
                                dialog
                                    .show_error_toast(&gettext("Cannot create invite link"), &err);
                            }
                        }
                    }
                ));
            }
        ));
        links_group.add(&create_link_row);

        load_invite_links(dialog, &links_group, &links_rows, fid);
        page.add(&links_group);
    }

    // Save button group
    let save_group = adw::PreferencesGroup::new();
    let save_row = adw::PreferencesRow::builder().activatable(false).build();
    let save_btn = gtk::Button::builder()
        .label(gettext("Save Folder"))
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(6)
        .build();

    let original_name = initial.name.clone();
    let original_pinned = initial.pinned_chat_ids.clone();
    let color_id = initial.color_id;
    let is_shareable = initial.is_shareable;

    save_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        name_entry,
        #[weak]
        icon_row,
        #[weak]
        include_contacts,
        #[weak]
        include_non_contacts,
        #[weak]
        include_groups,
        #[weak]
        include_channels,
        #[weak]
        include_bots,
        #[weak]
        exclude_muted,
        #[weak]
        exclude_read,
        #[weak]
        exclude_archived,
        #[strong]
        included_ids,
        #[strong]
        excluded_ids,
        move |btn| {
            let trimmed_name = name_entry.text().replace('\n', " ").trim().to_string();
            if trimmed_name.is_empty() {
                name_entry.add_css_class("error");
                name_entry.grab_focus();
                dialog.show_toast(&gettext("Folder name cannot be empty"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };

            let folder_name = if trimmed_name == original_name.text.text {
                original_name.clone()
            } else {
                tdlib::types::ChatFolderName {
                    text: tdlib::types::FormattedText {
                        text: trimmed_name,
                        entities: Vec::new(),
                    },
                    animate_custom_emoji: original_name.animate_custom_emoji,
                }
            };

            let selected_icon = icon_choices
                .get(icon_row.selected() as usize)
                .cloned()
                .unwrap_or_else(|| "Custom".to_string());

            let folder = tdlib::types::ChatFolder {
                name: folder_name,
                icon: Some(tdlib::types::ChatFolderIcon {
                    name: selected_icon,
                }),
                color_id,
                is_shareable,
                pinned_chat_ids: original_pinned.clone(),
                included_chat_ids: included_ids.borrow().clone(),
                excluded_chat_ids: excluded_ids.borrow().clone(),
                exclude_muted: exclude_muted.is_active(),
                exclude_read: exclude_read.is_active(),
                exclude_archived: exclude_archived.is_active(),
                include_contacts: include_contacts.is_active(),
                include_non_contacts: include_non_contacts.is_active(),
                include_bots: include_bots.is_active(),
                include_groups: include_groups.is_active(),
                include_channels: include_channels.is_active(),
            };

            btn.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                btn,
                async move {
                    let res = match folder_id {
                        Some(id) => tdlib::functions::edit_chat_folder(id, folder, client_id).await,
                        None => tdlib::functions::create_chat_folder(folder, client_id).await,
                    };
                    match res {
                        Ok(_) => {
                            dialog.show_toast(&if folder_id.is_some() {
                                gettext("Folder saved")
                            } else {
                                gettext("Folder created")
                            });
                            dialog.pop_subpage();
                        }
                        Err(err) => {
                            btn.set_sensitive(true);
                            dialog.show_error_toast(&gettext("Failed to save folder"), &err);
                        }
                    }
                }
            ));
        }
    ));

    save_row.set_child(Some(&save_btn));
    save_group.add(&save_row);
    page.add(&save_group);

    dialog.push_preferences_subpage(&page_title, &page);
}

fn load_invite_links(
    dialog: &PreferencesDialog,
    group: &adw::PreferencesGroup,
    rows: &WeakWidgetList,
    folder_id: i32,
) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        group,
        #[strong]
        rows,
        async move {
            let res = tdlib::functions::get_chat_folder_invite_links(folder_id, client_id).await;
            clear_group_rows(&group, &rows);

            if let Ok(tdlib::enums::ChatFolderInviteLinks::ChatFolderInviteLinks(data)) = res {
                for link in data.invite_links {
                    let title = if link.name.is_empty() {
                        link.invite_link.clone()
                    } else {
                        link.name.clone()
                    };
                    let subtitle = if link.name.is_empty() {
                        gettext_f(
                            "{count} chats",
                            &[("count", &link.chat_ids.len().to_string())],
                        )
                    } else {
                        format!(
                            "{} • {}",
                            link.invite_link,
                            gettext_f(
                                "{count} chats",
                                &[("count", &link.chat_ids.len().to_string())],
                            )
                        )
                    };

                    let row = adw::ActionRow::builder()
                        .title(&title)
                        .subtitle(&subtitle)
                        .use_markup(false)
                        .build();

                    let copy_btn = gtk::Button::builder()
                        .icon_name("edit-copy-symbolic")
                        .tooltip_text(gettext("Copy Invite Link"))
                        .css_classes(["flat"])
                        .valign(gtk::Align::Center)
                        .build();
                    let url_for_copy = link.invite_link.clone();
                    copy_btn.connect_clicked(clone!(
                        #[weak]
                        dialog,
                        move |btn| {
                            btn.clipboard().set_text(&url_for_copy);
                            dialog.show_toast(&gettext("Invite link copied"));
                        }
                    ));

                    let delete_btn = gtk::Button::builder()
                        .icon_name("user-trash-symbolic")
                        .tooltip_text(gettext("Delete Invite Link"))
                        .css_classes(["flat", "error"])
                        .valign(gtk::Align::Center)
                        .build();
                    let url_for_delete = link.invite_link;
                    let rows_clone = rows.clone();
                    delete_btn.connect_clicked(clone!(
                        #[weak]
                        dialog,
                        #[weak]
                        group,
                        move |btn| {
                            let Some(cid) = dialog.client_id() else {
                                return;
                            };
                            btn.set_sensitive(false);
                            let url = url_for_delete.clone();
                            let rows_inner = rows_clone.clone();
                            utils::spawn(clone!(
                                #[weak]
                                dialog,
                                #[weak]
                                group,
                                #[weak]
                                btn,
                                async move {
                                    match tdlib::functions::delete_chat_folder_invite_link(
                                        folder_id, url, cid,
                                    )
                                    .await
                                    {
                                        Ok(()) => {
                                            dialog.show_toast(&gettext("Invite link deleted"));
                                            load_invite_links(
                                                &dialog,
                                                &group,
                                                &rows_inner,
                                                folder_id,
                                            );
                                        }
                                        Err(err) => {
                                            btn.set_sensitive(true);
                                            dialog.show_error_toast(
                                                &gettext("Failed to delete invite link"),
                                                &err,
                                            );
                                        }
                                    }
                                }
                            ));
                        }
                    ));

                    row.add_suffix(&copy_btn);
                    row.add_suffix(&delete_btn);
                    group.add(&row);
                    push_weak_row(&rows, &row);
                }
            }
        }
    ));
}

struct SpecificChatLists {
    included_group: glib::WeakRef<adw::PreferencesGroup>,
    excluded_group: glib::WeakRef<adw::PreferencesGroup>,
    included_rows: WeakWidgetList,
    excluded_rows: WeakWidgetList,
    included_ids: Rc<RefCell<Vec<i64>>>,
    excluded_ids: Rc<RefCell<Vec<i64>>>,
}

impl SpecificChatLists {
    fn rebuild_all(self: &Rc<Self>, dialog: &PreferencesDialog) {
        self.rebuild_side(dialog, true);
        self.rebuild_side(dialog, false);
    }

    fn rebuild_side(self: &Rc<Self>, dialog: &PreferencesDialog, is_included: bool) {
        let (group_ref, rows, target_ids, opposite_ids) = if is_included {
            (
                &self.included_group,
                &self.included_rows,
                &self.included_ids,
                &self.excluded_ids,
            )
        } else {
            (
                &self.excluded_group,
                &self.excluded_rows,
                &self.excluded_ids,
                &self.included_ids,
            )
        };

        let Some(group) = group_ref.upgrade() else {
            return;
        };

        clear_group_rows(&group, rows);

        let Some(session) = dialog.session_model() else {
            return;
        };
        let client_id = dialog.client_id();

        let ids_snapshot = target_ids.borrow().clone();
        for chat_id in ids_snapshot {
            let fallback = format!("Chat {chat_id}");
            let title = session
                .try_chat(chat_id)
                .map(|c| c.title())
                .unwrap_or_else(|| fallback.clone());

            let row = adw::ActionRow::builder()
                .title(&title)
                .use_markup(false)
                .build();

            let avatar = make_chat_avatar(&session, chat_id, &title);
            row.add_prefix(&avatar);

            if let Some(cid) = client_id {
                resolve_chat_title_async(&session, chat_id, cid, &row, &avatar);
            }

            let remove_btn = gtk::Button::builder()
                .icon_name("list-remove-symbolic")
                .tooltip_text(gettext("Remove Chat"))
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .build();
            let this = self.clone();
            remove_btn.connect_clicked(clone!(
                #[weak]
                dialog,
                #[strong]
                target_ids,
                move |_| {
                    target_ids.borrow_mut().retain(|&id| id != chat_id);
                    this.rebuild_side(&dialog, is_included);
                }
            ));
            row.add_suffix(&remove_btn);
            group.add(&row);
            push_weak_row(rows, &row);
        }

        let add_row = adw::ActionRow::builder()
            .title(gettext("Add Chat…"))
            .activatable(true)
            .build();
        add_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        add_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let this = self.clone();
        let target_ids_clone = target_ids.clone();
        let opposite_ids_clone = opposite_ids.clone();
        add_row.connect_activated(clone!(
            #[weak]
            dialog,
            move |_| {
                let picker_title = if is_included {
                    gettext("Include Chats")
                } else {
                    gettext("Exclude Chats")
                };
                let this_inner = this.clone();
                push_chat_picker_subpage(
                    &dialog,
                    &picker_title,
                    &target_ids_clone,
                    &opposite_ids_clone,
                    clone!(
                        #[weak]
                        dialog,
                        move || {
                            this_inner.rebuild_all(&dialog);
                        }
                    ),
                );
            }
        ));
        group.add(&add_row);
        push_weak_row(rows, &add_row);
    }
}

fn collect_all_chats(session: &model::ClientStateSession) -> Vec<model::Chat> {
    let mut chats = Vec::new();
    let mut seen = HashSet::new();

    for chat_list in [session.main_chat_list(), session.archive_chat_list()] {
        for idx in 0..chat_list.n_items() {
            let Some(item) = chat_list.item(idx) else {
                continue;
            };
            let Ok(list_item) = item.downcast::<model::ChatListItem>() else {
                continue;
            };
            let Some(chat) = list_item.chat() else {
                continue;
            };
            if seen.insert(chat.id()) {
                chats.push(chat);
            }
        }
    }

    chats
}

fn push_chat_picker_subpage<F: Fn() + 'static>(
    dialog: &PreferencesDialog,
    title: &str,
    target_ids: &Rc<RefCell<Vec<i64>>>,
    opposite_ids: &Rc<RefCell<Vec<i64>>>,
    on_changed: F,
) {
    let Some(session) = dialog.session_model() else {
        return;
    };

    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();

    let search_clamp = adw::Clamp::builder()
        .maximum_size(600)
        .margin_top(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search chats…"))
        .build();
    search_clamp.set_child(Some(&search_entry));
    container.append(&search_clamp);

    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_bottom(18)
        .margin_start(12)
        .margin_end(12)
        .build();

    let clamp = adw::Clamp::builder().maximum_size(600).build();
    clamp.set_child(Some(&list_box));

    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    container.append(&scrolled);

    let on_changed = Rc::new(on_changed);
    let rows_meta: Rc<RefCell<Vec<(adw::ActionRow, String)>>> = Rc::new(RefCell::new(Vec::new()));

    let chats = collect_all_chats(&session);
    if chats.is_empty() {
        let empty_row = adw::ActionRow::builder()
            .title(gettext("No chats loaded"))
            .sensitive(false)
            .build();
        list_box.append(&empty_row);
    } else {
        for chat in chats {
            let chat_id = chat.id();
            let chat_title = chat.title();
            let row = adw::ActionRow::builder()
                .title(&chat_title)
                .use_markup(false)
                .activatable(true)
                .build();

            let avatar = ui::Avatar::new();
            avatar.set_size(32);
            avatar.set_valign(gtk::Align::Center);
            avatar.set_item(Some(chat.upcast()));
            row.add_prefix(&avatar);

            let check = gtk::CheckButton::builder()
                .active(target_ids.borrow().contains(&chat_id))
                .valign(gtk::Align::Center)
                .build();

            check.connect_toggled(clone!(
                #[strong]
                target_ids,
                #[strong]
                opposite_ids,
                #[strong]
                on_changed,
                move |cb| {
                    let mut target = target_ids.borrow_mut();
                    if cb.is_active() {
                        if !target.contains(&chat_id) {
                            target.push(chat_id);
                        }
                        opposite_ids.borrow_mut().retain(|&id| id != chat_id);
                    } else {
                        target.retain(|&id| id != chat_id);
                    }
                    drop(target);
                    on_changed();
                }
            ));

            row.add_suffix(&check);
            row.set_activatable_widget(Some(&check));
            list_box.append(&row);
            rows_meta
                .borrow_mut()
                .push((row, chat_title.to_lowercase()));
        }
    }

    search_entry.connect_search_changed(clone!(
        #[strong]
        rows_meta,
        move |entry| {
            let query = entry.text().trim().to_lowercase();
            for (row, title_lower) in rows_meta.borrow().iter() {
                row.set_visible(query.is_empty() || title_lower.contains(&query));
            }
        }
    ));

    dialog.push_widget_subpage(title, &container);
}
