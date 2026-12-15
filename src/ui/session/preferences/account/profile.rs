use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::{self, clone};

use super::super::{form_kit, PreferencesDialog};
use super::subpages;
use crate::model;
use crate::utils;

pub(super) struct ProfileInfoState {
    pub(super) group: adw::PreferencesGroup,
    pub(super) bio_row: adw::EntryRow,
    pub(super) bio_len_label: gtk::Label,
    pub(super) bio_max_len: Rc<Cell<usize>>,
    pub(super) birthdate_row: adw::ActionRow,
    pub(super) birthdate: Rc<RefCell<Option<tdlib::types::Birthdate>>>,
    pub(super) personal_channel_row: adw::ActionRow,
    pub(super) personal_chat_id: Rc<Cell<i64>>,
}

pub(super) fn build_profile_info_group(
    dialog: &PreferencesDialog,
    _session_model: Option<&model::ClientStateSession>,
    me: Option<&model::User>,
) -> ProfileInfoState {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Profile Information"))
        .build();

    let first_name_row = adw::EntryRow::builder()
        .title(gettext("First Name"))
        .build();
    let last_name_row = adw::EntryRow::builder().title(gettext("Last Name")).build();

    if let Some(me) = me {
        first_name_row.set_text(&me.first_name());
        last_name_row.set_text(&me.last_name());
    }
    first_name_row.set_show_apply_button(true);
    last_name_row.set_show_apply_button(true);

    connect_name_apply(&first_name_row, dialog, &first_name_row, &last_name_row);
    connect_name_apply(&last_name_row, dialog, &first_name_row, &last_name_row);

    group.add(&first_name_row);
    group.add(&last_name_row);

    let bio_row = adw::EntryRow::builder().title(gettext("Bio")).build();
    bio_row.set_show_apply_button(true);

    let bio_max_len = Rc::new(Cell::new(70usize));
    let bio_len_label = gtk::Label::builder()
        .label("0/70")
        .css_classes(["dim-label", "caption", "numeric"])
        .valign(gtk::Align::Center)
        .build();
    bio_row.add_suffix(&bio_len_label);

    bio_row.connect_changed(clone!(
        #[weak]
        bio_len_label,
        #[strong]
        bio_max_len,
        move |row| {
            update_bio_counter(row, &bio_len_label, bio_max_len.get());
        }
    ));

    bio_row.connect_apply(clone!(
        #[weak]
        dialog,
        move |row| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let bio = row.text().replace(['\r', '\n'], " ");
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    match model::SettingsDomain::new(client_id).set_bio(bio).await {
                        Ok(()) => dialog.show_toast(&gettext("Bio updated")),
                        Err(err) => dialog.show_error_toast(&gettext("Failed to update bio"), &err),
                    }
                }
            ));
        }
    ));

    group.add(&bio_row);

    let username_row = adw::EntryRow::builder().title(gettext("Username")).build();
    if let Some(me) = me {
        username_row.set_text(&me.username());
    }
    username_row.set_show_apply_button(true);

    username_row.connect_apply(clone!(
        #[weak]
        dialog,
        move |row| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let username = row.text().trim().trim_start_matches('@').to_string();
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_username(username.clone())
                        .await
                    {
                        Ok(()) => {
                            form_kit::set_entry_text_silently(&row, &username);
                            dialog.show_toast(&gettext("Username updated"));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to update username"), &err)
                        }
                    }
                }
            ));
        }
    ));

    group.add(&username_row);

    if let Some(me) = me {
        let handler_id = Rc::new(RefCell::new(Some(me.connect_notify_local(
            None,
            clone!(
                #[weak]
                first_name_row,
                #[weak]
                last_name_row,
                #[weak]
                username_row,
                move |user, pspec| match pspec.name() {
                    "first-name" => {
                        form_kit::set_entry_text_silently(&first_name_row, &user.first_name())
                    }
                    "last-name" => {
                        form_kit::set_entry_text_silently(&last_name_row, &user.last_name())
                    }
                    "username" => {
                        form_kit::set_entry_text_silently(&username_row, &user.username())
                    }
                    _ => {}
                }
            ),
        ))));
        group.connect_destroy(clone!(
            #[weak]
            me,
            move |_| {
                if let Some(id) = handler_id.borrow_mut().take() {
                    me.disconnect(id);
                }
            }
        ));
    }

    let birthdate: Rc<RefCell<Option<tdlib::types::Birthdate>>> = Rc::new(RefCell::new(None));
    let birthdate_row = adw::ActionRow::builder()
        .title(gettext("Birthdate"))
        .subtitle(gettext("Not set"))
        .use_markup(false)
        .activatable(true)
        .build();
    birthdate_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    birthdate_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[strong]
        birthdate,
        move |row| {
            subpages::push_birthdate_subpage(&dialog, row, &birthdate);
        }
    ));

    group.add(&birthdate_row);

    let personal_chat_id = Rc::new(Cell::new(0i64));
    let personal_channel_row = adw::ActionRow::builder()
        .title(gettext("Personal Channel"))
        .subtitle(gettext("None"))
        .use_markup(false)
        .activatable(true)
        .build();
    personal_channel_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    personal_channel_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[strong]
        personal_chat_id,
        move |row| {
            subpages::push_personal_channel_subpage(&dialog, row, &personal_chat_id);
        }
    ));

    group.add(&personal_channel_row);

    ProfileInfoState {
        group,
        bio_row,
        bio_len_label,
        bio_max_len,
        birthdate_row,
        birthdate,
        personal_channel_row,
        personal_chat_id,
    }
}

pub(super) fn load_account_details(
    dialog: &PreferencesDialog,
    session_model: Option<model::ClientStateSession>,
    me: model::User,
    client_id: i32,
    premium_badge: &gtk::Box,
    state: ProfileInfoState,
) {
    let user_id = me.id();

    // Load is_premium from TDLib User
    utils::spawn(clone!(
        #[weak]
        premium_badge,
        async move {
            if let Ok(td_user) = model::SettingsDomain::new(client_id).get_user(user_id).await {
                premium_badge.set_visible(td_user.is_premium);
            }
        }
    ));

    // Load bio_length_max option
    let bio_row = state.bio_row;
    let bio_len_label = state.bio_len_label;
    let bio_max_len = state.bio_max_len;
    utils::spawn(clone!(
        #[weak]
        bio_row,
        #[weak]
        bio_len_label,
        #[strong]
        bio_max_len,
        async move {
            if let Ok(Some(value)) = model::SettingsDomain::new(client_id)
                .get_option_integer("bio_length_max")
                .await
            {
                if let Ok(max) = usize::try_from(value) {
                    if max > 0 {
                        bio_max_len.set(max);
                        update_bio_counter(&bio_row, &bio_len_label, max);
                    }
                }
            }
        }
    ));

    // Load UserFullInfo (bio, birthdate, personal_chat_id)
    let birthdate_row = state.birthdate_row;
    let birthdate = state.birthdate;
    let personal_channel_row = state.personal_channel_row;
    let personal_chat_id = state.personal_chat_id;

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        bio_row,
        #[weak]
        bio_len_label,
        #[weak]
        birthdate_row,
        #[weak]
        personal_channel_row,
        async move {
            let full_info = match model::SettingsDomain::new(client_id)
                .get_user_full_info(user_id)
                .await
            {
                Ok(info) => info,
                Err(err) => {
                    dialog.show_error_toast(&gettext("Failed to load profile information"), &err);
                    return;
                }
            };

            let bio_text = full_info.bio.map(|b| b.text).unwrap_or_default();
            form_kit::set_entry_text_silently(&bio_row, &bio_text);
            update_bio_counter(&bio_row, &bio_len_label, bio_max_len.get());

            *birthdate.borrow_mut() = full_info.birthdate.clone();
            birthdate_row.set_subtitle(&subpages::format_birthdate(full_info.birthdate.as_ref()));

            personal_chat_id.set(full_info.personal_chat_id);
            let title = form_kit::resolve_chat_title(
                session_model.as_ref(),
                client_id,
                full_info.personal_chat_id,
            )
            .await;
            personal_channel_row.set_subtitle(&title);
        }
    ));
}

fn update_bio_counter(row: &adw::EntryRow, label: &gtk::Label, max_len: usize) {
    let count = row.text().chars().count();
    label.set_text(&format!("{count}/{max_len}"));
    if count > max_len {
        label.add_css_class("error");
        label.remove_css_class("dim-label");
    } else {
        label.remove_css_class("error");
        label.add_css_class("dim-label");
    }
}

fn connect_name_apply(
    row: &adw::EntryRow,
    dialog: &PreferencesDialog,
    first_name_row: &adw::EntryRow,
    last_name_row: &adw::EntryRow,
) {
    row.connect_apply(clone!(
        #[weak]
        dialog,
        #[weak]
        first_name_row,
        #[weak]
        last_name_row,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let first = first_name_row.text().trim().to_string();
            let last = last_name_row.text().trim().to_string();
            if first.is_empty() {
                dialog.show_toast(&gettext("First name cannot be empty"));
                return;
            }
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_name(first, last)
                        .await
                    {
                        Ok(()) => dialog.show_toast(&gettext("Name updated")),
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to update name"), &err)
                        }
                    }
                }
            ));
        }
    ));
}
