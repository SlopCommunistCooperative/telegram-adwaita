use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::glib::clone;

use super::PreferencesDialog;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("account")
        .title(gettext("Account"))
        .icon_name("avatar-default-symbolic")
        .build();

    let session_model = dialog.session_model();
    let me = session_model.as_ref().and_then(|s| s.me());
    let client_id = dialog.client_id();

    let (header_group, premium_badge) = build_profile_header_group(dialog, me.as_ref());
    page.add(&header_group);

    let info_state = build_profile_info_group(dialog, session_model.as_ref(), me.as_ref());
    page.add(&info_state.group);

    page.add(&build_account_actions_group(dialog));

    if let (Some(me), Some(client_id)) = (me, client_id) {
        load_account_details(
            dialog,
            session_model,
            me,
            client_id,
            &premium_badge,
            info_state,
        );
    }

    page
}

struct ProfileInfoState {
    group: adw::PreferencesGroup,
    bio_row: adw::EntryRow,
    bio_len_label: gtk::Label,
    bio_max_len: Rc<Cell<usize>>,
    birthdate_row: adw::ActionRow,
    birthdate: Rc<RefCell<Option<tdlib::types::Birthdate>>>,
    personal_channel_row: adw::ActionRow,
    personal_chat_id: Rc<Cell<i64>>,
}

fn build_profile_header_group(
    dialog: &PreferencesDialog,
    me: Option<&model::User>,
) -> (adw::PreferencesGroup, gtk::Box) {
    let group = adw::PreferencesGroup::new();

    let card_row = adw::PreferencesRow::builder()
        .activatable(false)
        .selectable(false)
        .build();

    let root_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(16)
        .margin_end(16)
        .halign(gtk::Align::Center)
        .build();

    let avatar = ui::Avatar::new();
    avatar.set_size(72);
    avatar.set_halign(gtk::Align::Center);
    avatar.set_item(me.map(|u| u.upcast_ref::<glib::Object>().clone()));
    root_box.append(&avatar);

    let info_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .halign(gtk::Align::Center)
        .build();

    let name_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();

    let name_label = gtk::Label::builder()
        .css_classes(["title-2"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    name_row.append(&name_label);

    let premium_badge = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .visible(false)
        .tooltip_text(gettext("Telegram Premium"))
        .build();
    let premium_icon = gtk::Image::from_icon_name("starred-symbolic");
    premium_icon.add_css_class("accent");
    let premium_label = gtk::Label::builder()
        .label(gettext("Premium"))
        .css_classes(["caption", "accent"])
        .build();
    premium_badge.append(&premium_icon);
    premium_badge.append(&premium_label);
    name_row.append(&premium_badge);

    info_box.append(&name_row);

    let username_label = gtk::Label::builder()
        .css_classes(["dim-label"])
        .selectable(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    info_box.append(&username_label);

    let phone_label = gtk::Label::builder()
        .css_classes(["dim-label", "caption"])
        .selectable(true)
        .build();
    info_box.append(&phone_label);

    root_box.append(&info_box);

    let button_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .margin_top(4)
        .build();

    let change_photo_btn = gtk::Button::builder()
        .label(gettext("Change Profile Photo"))
        .css_classes(["pill"])
        .build();
    let delete_photo_btn = gtk::Button::builder()
        .label(gettext("Delete Profile Photo"))
        .css_classes(["pill", "destructive-action"])
        .build();

    button_box.append(&change_photo_btn);
    button_box.append(&delete_photo_btn);
    root_box.append(&button_box);

    card_row.set_child(Some(&root_box));
    group.add(&card_row);

    let update_header = clone!(
        #[weak]
        name_label,
        #[weak]
        username_label,
        #[weak]
        phone_label,
        #[weak]
        delete_photo_btn,
        move |user: Option<&model::User>| {
            if let Some(user) = user {
                name_label.set_text(&strings::user_display_name(user, true));

                let username = user.username();
                if username.is_empty() {
                    username_label.set_visible(false);
                } else {
                    username_label.set_text(&format!("@{username}"));
                    username_label.set_visible(true);
                }

                let phone = user.phone_number();
                if phone.is_empty() {
                    phone_label.set_visible(false);
                } else {
                    let formatted = if phone.starts_with('+') {
                        phone
                    } else {
                        format!("+{phone}")
                    };
                    phone_label.set_text(&formatted);
                    phone_label.set_visible(true);
                }

                delete_photo_btn.set_sensitive(user.avatar().is_some());
            } else {
                name_label.set_text(&gettext("Unknown"));
                username_label.set_visible(false);
                phone_label.set_visible(false);
                delete_photo_btn.set_sensitive(false);
            }
        }
    );

    update_header(me);

    if let Some(me) = me {
        let handler_id = Rc::new(RefCell::new(Some(me.connect_notify_local(
            None,
            move |user, pspec| {
                if matches!(
                    pspec.name(),
                    "first-name" | "last-name" | "username" | "phone-number" | "avatar"
                ) {
                    update_header(Some(user));
                }
            },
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

    change_photo_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_change_profile_photo(&dialog).await;
                }
            ));
        }
    ));

    delete_photo_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_delete_profile_photo(&dialog).await;
                }
            ));
        }
    ));

    (group, premium_badge)
}

async fn on_change_profile_photo(dialog: &PreferencesDialog) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let file_dialog = gtk::FileDialog::builder()
        .title(gettext("Select Profile Photo"))
        .modal(true)
        .build();

    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Images")));
    filter.add_mime_type("image/*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    file_dialog.set_filters(Some(&filters));
    file_dialog.set_default_filter(Some(&filter));

    let parent = dialog.root().and_downcast::<gtk::Window>();
    let Ok(file) = file_dialog.open_future(parent.as_ref()).await else {
        return;
    };

    let Some(path) = file.path().and_then(|p| p.to_str().map(str::to_owned)) else {
        dialog.show_toast(&gettext("Could not access the selected file"));
        return;
    };

    let photo = tdlib::enums::InputChatPhoto::Static(tdlib::types::InputChatPhotoStatic {
        photo: tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal { path }),
    });

    let settings_domain = model::SettingsDomain::new(client_id);
    match settings_domain.set_profile_photo(photo, true).await {
        Ok(()) => dialog.show_toast(&gettext("Profile photo updated")),
        Err(err) => dialog.show_error_toast(&gettext("Failed to update profile photo"), &err),
    }
}

async fn on_delete_profile_photo(dialog: &PreferencesDialog) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };
    let Some(me) = dialog.session_model().and_then(|s| s.me()) else {
        return;
    };

    let settings_domain = model::SettingsDomain::new(client_id);
    let photos = match settings_domain.get_user_profile_photos(me.id(), 0, 1).await {
        Ok(photos) => photos,
        Err(err) => {
            dialog.show_error_toast(&gettext("Failed to load profile photos"), &err);
            return;
        }
    };

    let Some(photo) = photos.photos.first() else {
        dialog.show_toast(&gettext("No profile photo to delete"));
        return;
    };
    let photo_id = photo.id;

    let alert = adw::AlertDialog::builder()
        .heading(gettext("Delete Profile Photo?"))
        .body(gettext(
            "Your current profile photo will be permanently deleted.",
        ))
        .build();
    alert.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("delete", &gettext("_Delete")),
    ]);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

    if alert.choose_future(Some(dialog)).await != "delete" {
        return;
    }

    match settings_domain.delete_profile_photo(photo_id).await {
        Ok(()) => dialog.show_toast(&gettext("Profile photo deleted")),
        Err(err) => dialog.show_error_toast(&gettext("Failed to delete profile photo"), &err),
    }
}

fn build_profile_info_group(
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
                            set_entry_text_silently(&row, &username);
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
                    "first-name" => set_entry_text_silently(&first_name_row, &user.first_name()),
                    "last-name" => set_entry_text_silently(&last_name_row, &user.last_name()),
                    "username" => set_entry_text_silently(&username_row, &user.username()),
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
            push_birthdate_subpage(&dialog, row, &birthdate);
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
            push_personal_channel_subpage(&dialog, row, &personal_chat_id);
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

fn load_account_details(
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
            set_entry_text_silently(&bio_row, &bio_text);
            update_bio_counter(&bio_row, &bio_len_label, bio_max_len.get());

            *birthdate.borrow_mut() = full_info.birthdate.clone();
            birthdate_row.set_subtitle(&format_birthdate(full_info.birthdate.as_ref()));

            personal_chat_id.set(full_info.personal_chat_id);
            let title = resolve_chat_title(
                session_model.as_ref(),
                full_info.personal_chat_id,
                client_id,
            )
            .await;
            personal_channel_row.set_subtitle(&title);
        }
    ));
}

fn push_birthdate_subpage(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    birthdate: &Rc<RefCell<Option<tdlib::types::Birthdate>>>,
) {
    let subpage = adw::PreferencesPage::new();
    let date_group = adw::PreferencesGroup::builder()
        .title(gettext("Birthdate"))
        .description(gettext(
            "Choose your day and month of birth. Including the year is optional.",
        ))
        .build();

    let current = birthdate.borrow().clone();
    let current_year = glib::DateTime::now_local()
        .map(|dt| dt.year())
        .unwrap_or(2026);

    let day_row = adw::SpinRow::with_range(1.0, 31.0, 1.0);
    day_row.set_title(&gettext("Day"));
    day_row.set_value(
        current
            .as_ref()
            .map(|b| b.day.clamp(1, 31) as f64)
            .unwrap_or(1.0),
    );

    let month_row = adw::SpinRow::with_range(1.0, 12.0, 1.0);
    month_row.set_title(&gettext("Month"));
    month_row.set_value(
        current
            .as_ref()
            .map(|b| b.month.clamp(1, 12) as f64)
            .unwrap_or(1.0),
    );

    let has_year = current.as_ref().is_some_and(|b| b.year > 0);
    let include_year_row = adw::SwitchRow::builder()
        .title(gettext("Include Year"))
        .active(has_year)
        .build();

    let year_row = adw::SpinRow::with_range(1900.0, current_year as f64, 1.0);
    year_row.set_title(&gettext("Year"));
    year_row.set_value(
        current
            .as_ref()
            .filter(|b| b.year > 0)
            .map(|b| b.year.clamp(1900, current_year) as f64)
            .unwrap_or(2000.0),
    );
    include_year_row
        .bind_property("active", &year_row, "sensitive")
        .sync_create()
        .build();

    date_group.add(&day_row);
    date_group.add(&month_row);
    date_group.add(&include_year_row);
    date_group.add(&year_row);
    subpage.add(&date_group);

    let action_group = adw::PreferencesGroup::new();

    let save_row = adw::ButtonRow::builder()
        .title(gettext("Save Birthdate"))
        .css_classes(["suggested-action"])
        .build();
    let remove_row = adw::ButtonRow::builder()
        .title(gettext("Remove Birthdate"))
        .css_classes(["destructive-action"])
        .sensitive(current.is_some())
        .build();

    save_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[weak]
        day_row,
        #[weak]
        month_row,
        #[weak]
        include_year_row,
        #[weak]
        year_row,
        #[strong]
        birthdate,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let day = day_row.value() as i32;
            let month = month_row.value() as i32;
            let year = if include_year_row.is_active() {
                year_row.value() as i32
            } else {
                0
            };

            let check_year = if year > 0 { year } else { 2000 };
            if glib::DateTime::from_local(check_year, month, day, 0, 0, 0.0).is_err() {
                dialog.show_toast(&gettext("Invalid date"));
                return;
            }

            let new_birthdate = tdlib::types::Birthdate { day, month, year };
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                main_row,
                #[strong]
                birthdate,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_birthdate(Some(new_birthdate.clone()))
                        .await
                    {
                        Ok(()) => {
                            *birthdate.borrow_mut() = Some(new_birthdate.clone());
                            main_row.set_subtitle(&format_birthdate(Some(&new_birthdate)));
                            dialog.pop_subpage();
                            dialog.show_toast(&gettext("Birthdate updated"));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to update birthdate"), &err)
                        }
                    }
                }
            ));
        }
    ));

    remove_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[strong]
        birthdate,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                main_row,
                #[strong]
                birthdate,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_birthdate(None)
                        .await
                    {
                        Ok(()) => {
                            *birthdate.borrow_mut() = None;
                            main_row.set_subtitle(&format_birthdate(None));
                            dialog.pop_subpage();
                            dialog.show_toast(&gettext("Birthdate removed"));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to remove birthdate"), &err)
                        }
                    }
                }
            ));
        }
    ));

    action_group.add(&save_row);
    action_group.add(&remove_row);
    subpage.add(&action_group);

    dialog.push_preferences_subpage(&gettext("Birthdate"), &subpage);
}

fn push_personal_channel_subpage(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    personal_chat_id: &Rc<Cell<i64>>,
) {
    let subpage = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Personal Channel"))
        .description(gettext(
            "Display one of your public channels on your profile page.",
        ))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading channels…"))
        .build();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .valign(gtk::Align::Center)
        .build();
    loading_row.add_suffix(&spinner);
    group.add(&loading_row);
    subpage.add(&group);

    dialog.push_preferences_subpage(&gettext("Personal Channel"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        return;
    };
    let session_model = dialog.session_model();
    let current_id = personal_chat_id.get();

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[weak]
        group,
        #[weak]
        loading_row,
        #[strong]
        personal_chat_id,
        async move {
            let chats = match model::SettingsDomain::new(client_id)
                .get_suitable_personal_chats()
                .await
            {
                Ok(chats) => chats,
                Err(err) => {
                    group.remove(&loading_row);
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Could not load channels"))
                        .subtitle(&err.message)
                        .use_markup(false)
                        .build();
                    group.add(&err_row);
                    dialog.show_error_toast(&gettext("Failed to load suitable channels"), &err);
                    return;
                }
            };

            group.remove(&loading_row);

            let none_row = build_personal_channel_option_row(
                &dialog,
                &main_row,
                &personal_chat_id,
                0,
                &gettext("None"),
                Some(&gettext("Do not display a personal channel")),
                current_id == 0,
            );
            group.add(&none_row);

            for chat_id in chats.chat_ids {
                let title = resolve_chat_title(session_model.as_ref(), chat_id, client_id).await;
                let row = build_personal_channel_option_row(
                    &dialog,
                    &main_row,
                    &personal_chat_id,
                    chat_id,
                    &title,
                    None,
                    current_id == chat_id,
                );
                group.add(&row);
            }
        }
    ));
}

fn build_personal_channel_option_row(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    personal_chat_id: &Rc<Cell<i64>>,
    chat_id: i64,
    title: &str,
    subtitle: Option<&str>,
    is_selected: bool,
) -> adw::ActionRow {
    let builder = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .activatable(true);
    let row = if let Some(subtitle) = subtitle {
        builder.subtitle(subtitle).build()
    } else {
        builder.build()
    };

    if is_selected {
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("accent");
        row.add_suffix(&check);
    }

    let title_owned = title.to_owned();
    row.connect_activated(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[strong]
        personal_chat_id,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let title_owned = title_owned.clone();
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                main_row,
                #[strong]
                personal_chat_id,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_personal_chat(chat_id)
                        .await
                    {
                        Ok(()) => {
                            personal_chat_id.set(chat_id);
                            main_row.set_subtitle(&title_owned);
                            dialog.pop_subpage();
                            if chat_id == 0 {
                                dialog.show_toast(&gettext("Personal channel removed"));
                            } else {
                                dialog.show_toast(&gettext("Personal channel updated"));
                            }
                        }
                        Err(err) => dialog
                            .show_error_toast(&gettext("Failed to update personal channel"), &err),
                    }
                }
            ));
        }
    ));

    row
}

fn build_account_actions_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Account Actions"))
        .build();

    let add_account_row = adw::ActionRow::builder()
        .title(gettext("Add Another Account"))
        .subtitle(gettext("Log in to an additional Telegram account"))
        .activatable(true)
        .build();
    add_account_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add_account_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    add_account_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            if let Some(app) = gio::Application::default() {
                app.activate_action("new-login-production-server", None);
            }
            dialog.close();
        }
    ));

    group.add(&add_account_row);

    let log_out_row = adw::ButtonRow::builder()
        .title(gettext("Log Out"))
        .css_classes(["destructive-action"])
        .build();

    log_out_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_log_out(&dialog).await;
                }
            ));
        }
    ));

    group.add(&log_out_row);

    group
}

async fn on_log_out(dialog: &PreferencesDialog) {
    let alert = adw::AlertDialog::builder()
        .heading(gettext("Log Out?"))
        .body(gettext(
            "Are you sure you want to log out of this account? Local session data will be removed.",
        ))
        .build();
    alert.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("log-out", &gettext("_Log Out")),
    ]);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.set_response_appearance("log-out", adw::ResponseAppearance::Destructive);

    if alert.choose_future(Some(dialog)).await != "log-out" {
        return;
    }

    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let client = dialog.session_model().and_then(|m| m.client());
    match model::SettingsDomain::new(client_id).log_out().await {
        Ok(()) => {
            if let Some(client) = client {
                client.remove();
            }
            dialog.close();
        }
        Err(err) => dialog.show_error_toast(&gettext("Failed to log out"), &err),
    }
}

fn set_entry_text_silently(row: &adw::EntryRow, text: &str) {
    if row.text() == text {
        return;
    }
    let had_apply = row.shows_apply_button();
    row.set_show_apply_button(false);
    row.set_text(text);
    row.set_show_apply_button(had_apply);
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

fn format_birthdate(birthdate: Option<&tdlib::types::Birthdate>) -> String {
    let Some(b) = birthdate else {
        return gettext("Not set");
    };

    let check_year = if b.year > 0 { b.year } else { 2000 };
    if let Ok(dt) = glib::DateTime::from_local(check_year, b.month, b.day, 0, 0, 0.0) {
        let fmt = if b.year > 0 { "%e %B %Y" } else { "%e %B" };
        if let Ok(formatted) = dt.format(fmt) {
            return formatted.trim().to_owned();
        }
    }

    if b.year > 0 {
        format!("{:02}/{:02}/{}", b.day, b.month, b.year)
    } else {
        format!("{:02}/{:02}", b.day, b.month)
    }
}

async fn resolve_chat_title(
    session_model: Option<&model::ClientStateSession>,
    chat_id: i64,
    client_id: i32,
) -> String {
    if chat_id == 0 {
        return gettext("None");
    }
    if let Some(chat) = session_model.and_then(|s| s.try_chat(chat_id)) {
        return chat.title();
    }
    match model::SettingsDomain::new(client_id).get_chat(chat_id).await {
        Ok(chat) => chat.title,
        Err(_) => format!("Chat {chat_id}"),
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
