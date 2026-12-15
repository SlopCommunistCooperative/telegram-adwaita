use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::{self, clone};

use super::super::form_kit::{self, ManagedGroupRows};
use super::super::PreferencesDialog;
use super::map_folder_icon;
use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

pub(super) fn push_join_by_link_subpage(dialog: &PreferencesDialog) {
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

    let preview_rows = ManagedGroupRows::new();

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
                    let res = model::SettingsDomain::new(client_id)
                        .check_chat_folder_invite_link(link.clone())
                        .await;
                    btn.set_sensitive(true);

                    preview_rows.clear(&preview_group);

                    match res {
                        Ok(info) => {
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
                            preview_rows.add(&preview_group, &header_row);

                            let selected_chats: Rc<RefCell<HashSet<i64>>> = Rc::new(RefCell::new(
                                info.missing_chat_ids.iter().copied().collect(),
                            ));

                            if let Some(session) = dialog.session_model() {
                                for chat_id in &info.missing_chat_ids {
                                    let cid = *chat_id;
                                    let title =
                                        form_kit::cached_chat_title(Some(&session), cid);
                                    let row = adw::ActionRow::builder()
                                        .title(&title)
                                        .subtitle(gettext("Will be joined and added"))
                                        .use_markup(false)
                                        .build();
                                    let avatar = form_kit::make_chat_avatar(&session, cid, &title);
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
                                    form_kit::resolve_chat_row_and_avatar(
                                        &session, client_id, cid, &row, &avatar,
                                    );

                                    preview_rows.add(&preview_group, &row);
                                }

                                for chat_id in &info.added_chat_ids {
                                    let cid = *chat_id;
                                    let title =
                                        form_kit::cached_chat_title(Some(&session), cid);
                                    let row = adw::ActionRow::builder()
                                        .title(&title)
                                        .subtitle(gettext("Already in folder"))
                                        .use_markup(false)
                                        .sensitive(false)
                                        .build();
                                    let avatar = form_kit::make_chat_avatar(&session, cid, &title);
                                    row.add_prefix(&avatar);
                                    form_kit::resolve_chat_row_and_avatar(
                                        &session, client_id, cid, &row, &avatar,
                                    );

                                    preview_rows.add(&preview_group, &row);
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
                                            match model::SettingsDomain::new(cid)
                                                .add_chat_folder_by_invite_link(link_str, chat_ids)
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
                            preview_rows.add(&preview_group, &add_row);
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

pub(super) fn load_invite_links(
    dialog: &PreferencesDialog,
    group: &adw::PreferencesGroup,
    rows: &ManagedGroupRows,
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
            let res = model::SettingsDomain::new(client_id)
                .get_chat_folder_invite_links(folder_id)
                .await;
            rows.clear(&group);

            if let Ok(data) = res {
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
                                    match model::SettingsDomain::new(cid)
                                        .delete_chat_folder_invite_link(folder_id, url)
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
                    rows.add(&group, &row);
                }
            }
        }
    ));
}
