use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::super::form_kit::{self, ManagedPageGroups};
use super::super::PreferencesDialog;
use super::{build_property_row, format_timestamp, update_two_factor_row_subtitle};
use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

pub(super) fn open_two_factor_subpage(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
) {
    let page = adw::PreferencesPage::new();
    let groups = ManagedPageGroups::new();

    let loading_group = adw::PreferencesGroup::new();
    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading two-step verification status…"))
        .sensitive(false)
        .use_markup(false)
        .build();
    loading_group.add(&loading_row);
    groups.add(&page, &loading_group);

    dialog.push_preferences_subpage(&gettext("Two-Step Verification"), &page);

    let Some(client_id) = dialog.client_id() else {
        groups.clear(&page);
        let unavailable_group = adw::PreferencesGroup::new();
        let unavailable_row = adw::ActionRow::builder()
            .title(gettext("No active session"))
            .sensitive(false)
            .use_markup(false)
            .build();
        unavailable_group.add(&unavailable_row);
        groups.add(&page, &unavailable_group);
        dialog.show_toast(&gettext("No active session"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        async move {
            match model::SettingsDomain::new(client_id)
                .get_password_state()
                .await
            {
                Ok(state) => {
                    populate_two_factor_page(&dialog, &two_factor_row, &page, &groups, &state);
                }
                Err(err) => {
                    groups.clear(&page);
                    let err_group = adw::PreferencesGroup::new();
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Unable to load two-step verification status"))
                        .subtitle(&err.message)
                        .sensitive(false)
                        .use_markup(false)
                        .build();
                    err_group.add(&err_row);
                    groups.add(&page, &err_group);
                    dialog.show_error_toast(
                        &gettext("Failed to load two-step verification status"),
                        &err,
                    );
                }
            }
        }
    ));
}

fn populate_two_factor_page(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
    state: &tdlib::types::PasswordState,
) {
    groups.clear(page);

    update_two_factor_row_subtitle(two_factor_row, state);

    groups.add(page, &build_two_factor_status_group(state));

    if let Some(code_info) = &state.recovery_email_address_code_info {
        let confirm_group =
            build_confirm_email_group(dialog, two_factor_row, page, groups, code_info);
        groups.add(page, &confirm_group);
    }

    if !state.has_password {
        let enable_group = build_enable_password_group(dialog, two_factor_row, page, groups);
        groups.add(page, &enable_group);
    } else {
        let change_group = build_change_password_group(dialog, two_factor_row, page, groups, state);
        groups.add(page, &change_group);

        let recovery_group = build_recovery_email_group(dialog, two_factor_row, page, groups);
        groups.add(page, &recovery_group);

        let disable_group = build_disable_password_group(dialog, two_factor_row, page, groups);
        groups.add(page, &disable_group);
    }
}

fn build_two_factor_status_group(state: &tdlib::types::PasswordState) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Current Status"))
        .build();

    let status_value = if state.has_password {
        gettext("Enabled")
    } else {
        gettext("Off")
    };
    group.add(&build_property_row(
        &gettext("Two-Step Verification"),
        &status_value,
    ));

    if state.has_password && !state.password_hint.is_empty() {
        group.add(&build_property_row(
            &gettext("Password Hint"),
            &state.password_hint,
        ));
    }

    let email_status = if let Some(info) = &state.recovery_email_address_code_info {
        gettext_f(
            "Pending confirmation ({email})",
            &[("email", &info.email_address_pattern)],
        )
    } else if state.has_recovery_email_address {
        if state.login_email_address_pattern.is_empty() {
            gettext("Configured")
        } else {
            gettext_f(
                "Configured ({email})",
                &[("email", &state.login_email_address_pattern)],
            )
        }
    } else {
        gettext("Not set")
    };
    group.add(&build_property_row(
        &gettext("Recovery Email"),
        &email_status,
    ));

    if state.pending_reset_date > 0 {
        let reset_date = format_timestamp(state.pending_reset_date);
        group.add(&build_property_row(
            &gettext("Pending Password Reset"),
            &reset_date,
        ));
    }

    group
}

fn build_confirm_email_group(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
    code_info: &tdlib::types::EmailAddressAuthenticationCodeInfo,
) -> adw::PreferencesGroup {
    let desc = gettext_f(
        "Enter the verification code sent to {email}.",
        &[("email", &code_info.email_address_pattern)],
    );
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Confirm Recovery Email"))
        .description(&desc)
        .build();

    let code_row = adw::EntryRow::builder()
        .title(gettext("Verification Code"))
        .use_markup(false)
        .build();
    let confirm_btn = adw::ButtonRow::builder()
        .title(gettext("Confirm Code"))
        .build();
    confirm_btn.add_css_class("suggested-action");

    group.add(&code_row);
    group.add(&confirm_btn);

    confirm_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        #[weak]
        code_row,
        #[weak]
        confirm_btn,
        move |_| {
            let code = code_row.text().trim().to_string();
            if code.is_empty() {
                dialog.show_toast(&gettext("Please enter the verification code"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            confirm_btn.set_sensitive(false);
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                two_factor_row,
                #[weak]
                page,
                #[strong]
                groups,
                #[weak]
                confirm_btn,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .check_recovery_email_address_code(code)
                        .await
                    {
                        Ok(new_state) => {
                            dialog.show_toast(&gettext("Recovery email confirmed"));
                            populate_two_factor_page(
                                &dialog,
                                &two_factor_row,
                                &page,
                                &groups,
                                &new_state,
                            );
                        }
                        Err(err) => {
                            confirm_btn.set_sensitive(true);
                            dialog.show_error_toast(
                                &gettext("Failed to verify recovery email code"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    ));

    group
}

fn build_enable_password_group(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Set Cloud Password"))
        .description(gettext(
            "Protect your account with an additional password required when logging in on new devices.",
        ))
        .build();

    let new_pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("New Password"))
        .use_markup(false)
        .build();
    let confirm_pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("Confirm Password"))
        .use_markup(false)
        .build();
    let hint_row = adw::EntryRow::builder()
        .title(gettext("Password Hint (optional)"))
        .use_markup(false)
        .build();
    let email_row = adw::EntryRow::builder()
        .title(gettext("Recovery Email (optional)"))
        .use_markup(false)
        .build();

    let enable_btn = adw::ButtonRow::builder()
        .title(gettext("Enable Two-Step Verification"))
        .build();
    enable_btn.add_css_class("suggested-action");

    group.add(&new_pw_row);
    group.add(&confirm_pw_row);
    group.add(&hint_row);
    group.add(&email_row);
    group.add(&enable_btn);

    enable_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        #[weak]
        new_pw_row,
        #[weak]
        confirm_pw_row,
        #[weak]
        hint_row,
        #[weak]
        email_row,
        #[weak]
        enable_btn,
        move |_| {
            let new_pw = new_pw_row.text().to_string();
            let confirm_pw = confirm_pw_row.text().to_string();
            let hint = hint_row.text().to_string();
            let email = email_row.text().trim().to_string();

            if new_pw.is_empty() {
                dialog.show_toast(&gettext("Please enter a password"));
                return;
            }
            if new_pw != confirm_pw {
                dialog.show_toast(&gettext("Passwords do not match"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            let set_email = !email.is_empty();
            enable_btn.set_sensitive(false);
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                two_factor_row,
                #[weak]
                page,
                #[strong]
                groups,
                #[weak]
                enable_btn,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_password(String::new(), new_pw, hint, set_email, email)
                        .await
                    {
                        Ok(new_state) => {
                            if new_state.recovery_email_address_code_info.is_some() {
                                dialog.show_toast(&gettext(
                                    "Confirmation code sent to recovery email",
                                ));
                            } else {
                                dialog.show_toast(&gettext("Two-step verification enabled"));
                            }
                            populate_two_factor_page(
                                &dialog,
                                &two_factor_row,
                                &page,
                                &groups,
                                &new_state,
                            );
                        }
                        Err(err) => {
                            enable_btn.set_sensitive(true);
                            dialog.show_error_toast(
                                &gettext("Failed to enable two-step verification"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    ));

    group
}

fn build_change_password_group(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
    state: &tdlib::types::PasswordState,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Change Password"))
        .build();

    let old_pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("Current Password"))
        .use_markup(false)
        .build();
    let new_pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("New Password"))
        .use_markup(false)
        .build();
    let confirm_pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("Confirm New Password"))
        .use_markup(false)
        .build();
    let hint_row = adw::EntryRow::builder()
        .title(gettext("New Password Hint (optional)"))
        .use_markup(false)
        .build();
    hint_row.set_text(&state.password_hint);

    let change_btn = adw::ButtonRow::builder()
        .title(gettext("Change Password"))
        .build();
    change_btn.add_css_class("suggested-action");

    group.add(&old_pw_row);
    group.add(&new_pw_row);
    group.add(&confirm_pw_row);
    group.add(&hint_row);
    group.add(&change_btn);

    change_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        #[weak]
        old_pw_row,
        #[weak]
        new_pw_row,
        #[weak]
        confirm_pw_row,
        #[weak]
        hint_row,
        #[weak]
        change_btn,
        move |_| {
            let old_pw = old_pw_row.text().to_string();
            let new_pw = new_pw_row.text().to_string();
            let confirm_pw = confirm_pw_row.text().to_string();
            let hint = hint_row.text().to_string();

            if old_pw.is_empty() {
                dialog.show_toast(&gettext("Please enter your current password"));
                return;
            }
            if new_pw.is_empty() {
                dialog.show_toast(&gettext("Please enter a new password"));
                return;
            }
            if new_pw != confirm_pw {
                dialog.show_toast(&gettext("New passwords do not match"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            change_btn.set_sensitive(false);
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                two_factor_row,
                #[weak]
                page,
                #[strong]
                groups,
                #[weak]
                change_btn,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_password(old_pw, new_pw, hint, false, String::new())
                        .await
                    {
                        Ok(new_state) => {
                            dialog.show_toast(&gettext("Password updated"));
                            populate_two_factor_page(
                                &dialog,
                                &two_factor_row,
                                &page,
                                &groups,
                                &new_state,
                            );
                        }
                        Err(err) => {
                            change_btn.set_sensitive(true);
                            dialog.show_error_toast(&gettext("Failed to change password"), &err);
                        }
                    }
                }
            ));
        }
    ));

    group
}

fn build_recovery_email_group(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Recovery Email"))
        .build();

    let pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("Current Password"))
        .use_markup(false)
        .build();
    let email_row = adw::EntryRow::builder()
        .title(gettext("New Recovery Email"))
        .use_markup(false)
        .build();

    let update_btn = adw::ButtonRow::builder()
        .title(gettext("Update Recovery Email"))
        .build();

    group.add(&pw_row);
    group.add(&email_row);
    group.add(&update_btn);

    update_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        #[weak]
        pw_row,
        #[weak]
        email_row,
        #[weak]
        update_btn,
        move |_| {
            let pw = pw_row.text().to_string();
            let email = email_row.text().trim().to_string();

            if pw.is_empty() {
                dialog.show_toast(&gettext("Please enter your current password"));
                return;
            }
            if email.is_empty() {
                dialog.show_toast(&gettext("Please enter a recovery email address"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            update_btn.set_sensitive(false);
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                two_factor_row,
                #[weak]
                page,
                #[strong]
                groups,
                #[weak]
                update_btn,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_recovery_email_address(pw, email)
                        .await
                    {
                        Ok(new_state) => {
                            if new_state.recovery_email_address_code_info.is_some() {
                                dialog.show_toast(&gettext(
                                    "Confirmation code sent to recovery email",
                                ));
                            } else {
                                dialog.show_toast(&gettext("Recovery email updated"));
                            }
                            populate_two_factor_page(
                                &dialog,
                                &two_factor_row,
                                &page,
                                &groups,
                                &new_state,
                            );
                        }
                        Err(err) => {
                            update_btn.set_sensitive(true);
                            dialog.show_error_toast(
                                &gettext("Failed to update recovery email"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    ));

    group
}

fn build_disable_password_group(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &ManagedPageGroups,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Turn Off Password"))
        .build();

    let pw_row = adw::PasswordEntryRow::builder()
        .title(gettext("Current Password"))
        .use_markup(false)
        .build();

    let disable_btn = adw::ButtonRow::builder()
        .title(gettext("Disable Two-Step Verification"))
        .build();
    disable_btn.add_css_class("destructive-action");

    group.add(&pw_row);
    group.add(&disable_btn);

    disable_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        #[weak]
        page,
        #[strong]
        groups,
        #[weak]
        pw_row,
        #[weak]
        disable_btn,
        move |_| {
            let old_pw = pw_row.text().to_string();
            if old_pw.is_empty() {
                dialog.show_toast(&gettext("Please enter your current password"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                two_factor_row,
                #[weak]
                page,
                #[strong]
                groups,
                #[weak]
                disable_btn,
                async move {
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Disable Two-Step Verification?"),
                        &gettext(
                            "Your account will no longer require a cloud password when logging in on new devices.",
                        ),
                        &gettext("Disable"),
                    )
                    .await;
                    if !confirmed {
                        return;
                    }

                    disable_btn.set_sensitive(false);
                    match model::SettingsDomain::new(client_id)
                        .set_password(
                            old_pw,
                            String::new(),
                            String::new(),
                            false,
                            String::new(),
                        )
                        .await
                    {
                        Ok(new_state) => {
                            dialog.show_toast(&gettext("Two-step verification disabled"));
                            populate_two_factor_page(
                                &dialog,
                                &two_factor_row,
                                &page,
                                &groups,
                                &new_state,
                            );
                        }
                        Err(err) => {
                            disable_btn.set_sensitive(true);
                            dialog.show_error_toast(
                                &gettext("Failed to disable two-step verification"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    ));

    group
}
