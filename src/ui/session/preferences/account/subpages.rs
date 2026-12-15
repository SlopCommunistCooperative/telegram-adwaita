use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk::glib::clone;

use super::super::{form_kit, PreferencesDialog};
use crate::model;
use crate::utils;

pub(super) fn push_birthdate_subpage(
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

pub(super) fn push_personal_channel_subpage(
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
                let title =
                    form_kit::resolve_chat_title(session_model.as_ref(), client_id, chat_id).await;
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

pub(super) fn format_birthdate(birthdate: Option<&tdlib::types::Birthdate>) -> String {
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
