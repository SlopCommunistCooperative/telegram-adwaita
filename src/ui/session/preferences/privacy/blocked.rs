use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::{self, clone};

use super::super::{form_kit, PreferencesDialog};
use crate::i18n::ngettext_f;
use crate::model;
use crate::utils;

pub(super) fn build_blocked_users_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Blocked Users"))
        .build();

    let blocked_row = adw::ActionRow::builder()
        .title(gettext("Blocked Users"))
        .subtitle(gettext("Loading…"))
        .activatable(true)
        .build();
    blocked_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    let blocked_count = Rc::new(Cell::new(0i32));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[weak]
            blocked_row,
            #[strong]
            blocked_count,
            async move {
                match model::SettingsDomain::new(client_id)
                    .get_blocked_message_senders(tdlib::enums::BlockList::Main, 0, 1)
                    .await
                {
                    Ok(senders) => {
                        blocked_count.set(senders.total_count);
                        update_blocked_count_subtitle(&blocked_row, senders.total_count);
                    }
                    Err(err) => {
                        log::warn!("Failed to load blocked users count: {err:?}");
                        blocked_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));
    } else {
        blocked_row.set_subtitle(&gettext("Unavailable"));
    }

    blocked_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[strong]
        blocked_count,
        move |row| {
            open_blocked_users_subpage(&dialog, row, &blocked_count);
        }
    ));

    group.add(&blocked_row);
    group
}

fn update_blocked_count_subtitle(row: &adw::ActionRow, count: i32) {
    if count <= 0 {
        row.set_subtitle(&gettext("None"));
    } else {
        row.set_subtitle(&ngettext_f(
            "{num} blocked account",
            "{num} blocked accounts",
            count as u32,
            &[("num", &count.to_string())],
        ));
    }
}

fn build_empty_blocked_row() -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(gettext("No Blocked Users"))
        .subtitle(gettext("Users and chats you block will appear here"))
        .sensitive(false)
        .build()
}

fn open_blocked_users_subpage(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    blocked_count: &Rc<Cell<i32>>,
) {
    let subpage = adw::PreferencesPage::new();
    let list_group = adw::PreferencesGroup::builder()
        .title(gettext("Blocked Accounts"))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading…"))
        .sensitive(false)
        .build();
    list_group.add(&loading_row);
    subpage.add(&list_group);

    dialog.push_preferences_subpage(&gettext("Blocked Users"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        list_group.remove(&loading_row);
        list_group.add(&build_empty_blocked_row());
        return;
    };

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[weak]
        list_group,
        #[weak]
        loading_row,
        #[strong]
        blocked_count,
        async move {
            let settings_domain = model::SettingsDomain::new(client_id);
            match settings_domain
                .get_blocked_message_senders(tdlib::enums::BlockList::Main, 0, 100)
                .await
            {
                Ok(senders) => {
                    list_group.remove(&loading_row);
                    blocked_count.set(senders.total_count);
                    update_blocked_count_subtitle(&main_row, senders.total_count);

                    if senders.senders.is_empty() {
                        list_group.add(&build_empty_blocked_row());
                        return;
                    }

                    let remaining_rows = Rc::new(Cell::new(senders.senders.len()));
                    for sender in senders.senders {
                        let row = adw::ActionRow::builder()
                            .title(gettext("Loading…"))
                            .use_markup(false)
                            .build();
                        let avatar = adw::Avatar::new(36, None, true);
                        row.add_prefix(&avatar);

                        let unblock_button = gtk::Button::builder()
                            .label(gettext("Unblock"))
                            .valign(gtk::Align::Center)
                            .build();
                        row.add_suffix(&unblock_button);
                        list_group.add(&row);

                        let sender_for_resolve = sender.clone();
                        utils::spawn(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            row,
                            #[weak]
                            avatar,
                            async move {
                                let (title, subtitle) =
                                    resolve_sender_info(&dialog, &sender_for_resolve, client_id)
                                        .await;
                                row.set_title(&title);
                                if !subtitle.is_empty() {
                                    row.set_subtitle(&subtitle);
                                }
                                avatar.set_text(Some(&title));
                            }
                        ));

                        unblock_button.connect_clicked(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            main_row,
                            #[weak]
                            list_group,
                            #[weak]
                            row,
                            #[strong]
                            blocked_count,
                            #[strong]
                            remaining_rows,
                            move |btn| {
                                btn.set_sensitive(false);
                                let sender_to_unblock = sender.clone();
                                utils::spawn(clone!(
                                    #[weak]
                                    dialog,
                                    #[weak]
                                    main_row,
                                    #[weak]
                                    list_group,
                                    #[weak]
                                    row,
                                    #[weak]
                                    btn,
                                    #[strong]
                                    blocked_count,
                                    #[strong]
                                    remaining_rows,
                                    async move {
                                        match settings_domain
                                            .set_message_sender_block_list(sender_to_unblock, None)
                                            .await
                                        {
                                            Ok(()) => {
                                                list_group.remove(&row);
                                                let next_count =
                                                    (blocked_count.get() - 1).max(0);
                                                blocked_count.set(next_count);
                                                update_blocked_count_subtitle(
                                                    &main_row, next_count,
                                                );

                                                let next_remaining =
                                                    remaining_rows.get().saturating_sub(1);
                                                remaining_rows.set(next_remaining);
                                                if next_remaining == 0 {
                                                    if next_count == 0 {
                                                        list_group.add(&build_empty_blocked_row());
                                                    } else {
                                                        list_group.add(
                                                            &adw::ActionRow::builder()
                                                                .title(gettext(
                                                                    "More blocked accounts remain",
                                                                ))
                                                                .subtitle(gettext(
                                                                    "Reopen this page to load the next batch",
                                                                ))
                                                                .sensitive(false)
                                                                .build(),
                                                        );
                                                    }
                                                }
                                                dialog.show_toast(&gettext("Unblocked"));
                                            }
                                            Err(err) => {
                                                btn.set_sensitive(true);
                                                dialog.show_error_toast(
                                                    &gettext("Failed to unblock"),
                                                    &err,
                                                );
                                            }
                                        }
                                    }
                                ));
                            }
                        ));
                    }
                }
                Err(err) => {
                    list_group.remove(&loading_row);
                    dialog.show_error_toast(&gettext("Failed to load blocked users"), &err);
                    list_group.add(
                        &adw::ActionRow::builder()
                            .title(gettext("Failed to load blocked users"))
                            .sensitive(false)
                            .build(),
                    );
                }
            }
        }
    ));
}

pub(super) async fn resolve_sender_info(
    dialog: &PreferencesDialog,
    sender: &tdlib::enums::MessageSender,
    client_id: i32,
) -> (String, String) {
    let settings_domain = model::SettingsDomain::new(client_id);
    match sender {
        tdlib::enums::MessageSender::User(data) => {
            match settings_domain.get_user(data.user_id).await {
                Ok(user) => {
                    let title = if matches!(user.r#type, tdlib::enums::UserType::Deleted) {
                        gettext("Deleted Account")
                    } else {
                        let full = format!("{} {}", user.first_name, user.last_name)
                            .trim()
                            .to_string();
                        if !full.is_empty() {
                            full
                        } else if let Some(username) = user
                            .usernames
                            .as_ref()
                            .map(|u| u.editable_username.as_str())
                            .filter(|u| !u.is_empty())
                        {
                            format!("@{username}")
                        } else {
                            format!("User {}", data.user_id)
                        }
                    };

                    let subtitle = user
                        .usernames
                        .as_ref()
                        .map(|u| u.editable_username.as_str())
                        .filter(|u| !u.is_empty())
                        .map(|u| format!("@{u}"))
                        .or_else(|| {
                            (!user.phone_number.is_empty())
                                .then(|| format!("+{}", user.phone_number))
                        })
                        .unwrap_or_default();

                    (title, subtitle)
                }
                Err(_) => (format!("User {}", data.user_id), String::new()),
            }
        }
        tdlib::enums::MessageSender::Chat(data) => {
            let session = dialog.session_model();
            let title =
                form_kit::resolve_chat_title(session.as_ref(), client_id, data.chat_id).await;
            let subtitle = if title == form_kit::fallback_chat_title(data.chat_id) {
                String::new()
            } else {
                gettext("Chat")
            };
            (title, subtitle)
        }
    }
}
