mod blocked;
mod rules;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::i18n::ngettext_f;
use crate::model;
use crate::utils;

use super::{security_devices, PreferencesDialog};

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("privacy")
        .title(gettext("Privacy"))
        .icon_name("security-high-symbolic")
        .build();

    page.add(&security_devices::build_security_group(dialog));
    page.add(&rules::build_privacy_rules_group(dialog));
    page.add(&build_messages_read_receipts_group(dialog));
    page.add(&blocked::build_blocked_users_group(dialog));
    page.add(&build_auto_delete_account_group(dialog));

    page
}

fn build_messages_read_receipts_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Messages & Read Receipts")))
        .build();

    let read_date_row = adw::SwitchRow::builder()
        .title(gettext("Show Read Date in Private Chats"))
        .subtitle(gettext(
            "Allow others to see the exact time you read their messages",
        ))
        .sensitive(false)
        .build();

    let new_chat_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext(
            "Allow New Chats Only From Contacts & Premium",
        )))
        .subtitle(gettext(
            "Restrict non-contacts from starting new conversations with you",
        ))
        .sensitive(false)
        .build();

    let is_loading_read_date = Rc::new(Cell::new(false));
    let is_loading_new_chat = Rc::new(Cell::new(false));
    let saved_paid_star_count = Rc::new(Cell::new(0i64));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[weak]
            read_date_row,
            #[strong]
            is_loading_read_date,
            async move {
                match model::SettingsDomain::new(client_id)
                    .get_read_date_privacy_settings()
                    .await
                {
                    Ok(settings) => {
                        is_loading_read_date.set(true);
                        read_date_row.set_active(settings.show_read_date);
                        read_date_row.set_sensitive(true);
                        is_loading_read_date.set(false);
                    }
                    Err(err) => {
                        log::warn!("Failed to load read date privacy settings: {err:?}");
                        read_date_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));

        utils::spawn(clone!(
            #[weak]
            new_chat_row,
            #[strong]
            is_loading_new_chat,
            #[strong]
            saved_paid_star_count,
            async move {
                match model::SettingsDomain::new(client_id)
                    .get_new_chat_privacy_settings()
                    .await
                {
                    Ok(settings) => {
                        is_loading_new_chat.set(true);
                        saved_paid_star_count.set(settings.incoming_paid_message_star_count);
                        new_chat_row.set_active(!settings.allow_new_chats_from_unknown_users);
                        new_chat_row.set_sensitive(true);
                        is_loading_new_chat.set(false);
                    }
                    Err(err) => {
                        log::warn!("Failed to load new chat privacy settings: {err:?}");
                        new_chat_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));
    }

    read_date_row.connect_active_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        is_loading_read_date,
        move |row| {
            if is_loading_read_date.get() {
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let show_read_date = row.is_active();

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                is_loading_read_date,
                async move {
                    let settings = tdlib::types::ReadDatePrivacySettings { show_read_date };
                    if let Err(err) = model::SettingsDomain::new(client_id)
                        .set_read_date_privacy_settings(settings)
                        .await
                    {
                        dialog
                            .show_error_toast(&gettext("Failed to update read date privacy"), &err);
                        is_loading_read_date.set(true);
                        row.set_active(!show_read_date);
                        is_loading_read_date.set(false);
                    }
                }
            ));
        }
    ));

    new_chat_row.connect_active_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        is_loading_new_chat,
        #[strong]
        saved_paid_star_count,
        move |row| {
            if is_loading_new_chat.get() {
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let only_contacts_and_premium = row.is_active();
            let allow_unknown = !only_contacts_and_premium;
            let star_count = if allow_unknown {
                saved_paid_star_count.get()
            } else {
                0
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                is_loading_new_chat,
                async move {
                    let settings = tdlib::types::NewChatPrivacySettings {
                        allow_new_chats_from_unknown_users: allow_unknown,
                        incoming_paid_message_star_count: star_count,
                    };
                    if let Err(err) = model::SettingsDomain::new(client_id)
                        .set_new_chat_privacy_settings(settings)
                        .await
                    {
                        dialog
                            .show_error_toast(&gettext("Failed to update new chat privacy"), &err);
                        is_loading_new_chat.set(true);
                        row.set_active(!only_contacts_and_premium);
                        is_loading_new_chat.set(false);
                    }
                }
            ));
        }
    ));

    group.add(&read_date_row);
    group.add(&new_chat_row);
    group
}

struct DurationCombo {
    row: glib::WeakRef<adw::ComboRow>,
    string_list: gtk::StringList,
    values: Rc<RefCell<Vec<i32>>>,
    is_loading: Rc<Cell<bool>>,
    last_selected: Rc<Cell<u32>>,
}

impl DurationCombo {
    fn new(
        title: String,
        subtitle: Option<String>,
        options: &[(i32, String)],
    ) -> (adw::ComboRow, Rc<Self>) {
        let labels: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
        let string_list = gtk::StringList::new(&labels);
        let values: Vec<i32> = options.iter().map(|(val, _)| *val).collect();

        let builder = adw::ComboRow::builder()
            .title(title)
            .model(&string_list)
            .use_markup(false)
            .sensitive(false);
        let row = if let Some(sub) = subtitle {
            builder.subtitle(sub).build()
        } else {
            builder.build()
        };

        let state = Rc::new(Self {
            row: row.downgrade(),
            string_list,
            values: Rc::new(RefCell::new(values)),
            is_loading: Rc::new(Cell::new(false)),
            last_selected: Rc::new(Cell::new(0)),
        });
        (row, state)
    }

    fn apply_loaded_value(&self, value: i32, custom_label: impl FnOnce(i32) -> String) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        self.is_loading.set(true);
        let idx = {
            let mut vals = self.values.borrow_mut();
            if let Some(pos) = vals.iter().position(|&v| v == value) {
                pos as u32
            } else {
                vals.push(value);
                self.string_list.append(&custom_label(value));
                (vals.len() - 1) as u32
            }
        };
        row.set_selected(idx);
        row.set_sensitive(true);
        self.last_selected.set(idx);
        self.is_loading.set(false);
    }

    fn revert(&self, prev_idx: u32) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        self.is_loading.set(true);
        row.set_selected(prev_idx);
        self.last_selected.set(prev_idx);
        self.is_loading.set(false);
    }

    fn commit(&self, idx: u32) {
        self.last_selected.set(idx);
    }
}

fn build_auto_delete_account_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext(
            "Auto-Delete & Account Lifetime",
        )))
        .build();

    let auto_delete_options = [
        (0, gettext("Off")),
        (86400, gettext("1 Day")),
        (604800, gettext("1 Week")),
        (2678400, gettext("1 Month")),
        (7948800, gettext("3 Months")),
        (15811200, gettext("6 Months")),
        (31536000, gettext("1 Year")),
    ];
    let (auto_delete_row, auto_delete) = DurationCombo::new(
        gettext("Auto-Delete Messages"),
        Some(gettext(
            "Automatically delete messages in new chats started by you",
        )),
        &auto_delete_options,
    );

    let account_ttl_options = [
        (30, gettext("1 Month")),
        (90, gettext("3 Months")),
        (180, gettext("6 Months")),
        (365, gettext("12 Months")),
        (548, gettext("18 Months")),
        (730, gettext("24 Months")),
    ];
    let (account_ttl_row, account_ttl) = DurationCombo::new(
        gettext("If Away For"),
        Some(gettext(
            "Delete your account automatically after this period of inactivity",
        )),
        &account_ttl_options,
    );

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[strong]
            auto_delete,
            async move {
                match model::SettingsDomain::new(client_id)
                    .get_default_message_auto_delete_time()
                    .await
                {
                    Ok(data) => {
                        auto_delete.apply_loaded_value(data.time, utils::human_friendly_duration);
                    }
                    Err(err) => {
                        log::warn!("Failed to load default message auto-delete time: {err:?}");
                    }
                }
            }
        ));

        utils::spawn(clone!(
            #[strong]
            account_ttl,
            async move {
                match model::SettingsDomain::new(client_id).get_account_ttl().await {
                    Ok(ttl) => {
                        account_ttl.apply_loaded_value(ttl.days, |days| {
                            ngettext_f(
                                "{num} day",
                                "{num} days",
                                days.max(0) as u32,
                                &[("num", &days.to_string())],
                            )
                        });
                    }
                    Err(err) => {
                        log::warn!("Failed to load account TTL: {err:?}");
                    }
                }
            }
        ));
    }

    auto_delete_row.connect_selected_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        auto_delete,
        move |row| {
            if auto_delete.is_loading.get() {
                return;
            }
            let idx = row.selected();
            let prev_idx = auto_delete.last_selected.get();
            if idx == prev_idx {
                return;
            }
            let Some(time) = auto_delete.values.borrow().get(idx as usize).copied() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                auto_delete.revert(prev_idx);
                return;
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[strong]
                auto_delete,
                async move {
                    let msg_ttl = tdlib::types::MessageAutoDeleteTime { time };
                    match model::SettingsDomain::new(client_id)
                        .set_default_message_auto_delete_time(msg_ttl)
                        .await
                    {
                        Ok(()) => auto_delete.commit(idx),
                        Err(err) => {
                            dialog.show_error_toast(
                                &gettext("Failed to update auto-delete timer"),
                                &err,
                            );
                            auto_delete.revert(prev_idx);
                        }
                    }
                }
            ));
        }
    ));

    account_ttl_row.connect_selected_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        account_ttl,
        move |row| {
            if account_ttl.is_loading.get() {
                return;
            }
            let idx = row.selected();
            let prev_idx = account_ttl.last_selected.get();
            if idx == prev_idx {
                return;
            }
            let Some(days) = account_ttl.values.borrow().get(idx as usize).copied() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                account_ttl.revert(prev_idx);
                return;
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[strong]
                account_ttl,
                async move {
                    let ttl = tdlib::types::AccountTtl { days };
                    match model::SettingsDomain::new(client_id)
                        .set_account_ttl(ttl)
                        .await
                    {
                        Ok(()) => account_ttl.commit(idx),
                        Err(err) => {
                            dialog.show_error_toast(
                                &gettext("Failed to update account lifetime"),
                                &err,
                            );
                            account_ttl.revert(prev_idx);
                        }
                    }
                }
            ));
        }
    ));

    group.add(&auto_delete_row);
    group.add(&account_ttl_row);
    group
}
