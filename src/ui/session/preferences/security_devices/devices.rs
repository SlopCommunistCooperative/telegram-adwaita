use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::super::form_kit::{self, ManagedGroupRows};
use super::super::PreferencesDialog;
use super::{
    build_property_row, format_timestamp, join_non_empty, update_sessions_row_subtitle,
};
use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

const TTL_OPTIONS: &[(i32, &str)] = &[
    (7, "1 Week"),
    (30, "1 Month"),
    (90, "3 Months"),
    (180, "6 Months"),
    (365, "1 Year"),
];

pub(super) fn open_devices_subpage(dialog: &PreferencesDialog, sessions_row: &adw::ActionRow) {
    let page = adw::PreferencesPage::new();

    let this_device_group = adw::PreferencesGroup::builder()
        .title(gettext("This Device"))
        .build();
    let terminate_others_group = adw::PreferencesGroup::new();
    terminate_others_group.set_visible(false);

    let terminate_others_btn = adw::ButtonRow::builder()
        .title(gettext("Terminate All Other Sessions"))
        .build();
    terminate_others_btn.add_css_class("destructive-action");
    terminate_others_group.add(&terminate_others_btn);

    let other_sessions_group = adw::PreferencesGroup::builder()
        .title(gettext("Other Active Sessions"))
        .build();

    let auto_terminate_group = adw::PreferencesGroup::builder()
        .title(gettext("Automatically Terminate Old Sessions"))
        .build();

    let ttl_labels: Vec<String> = TTL_OPTIONS
        .iter()
        .map(|(_, label)| gettext(*label))
        .collect();
    let ttl_str_refs: Vec<&str> = ttl_labels.iter().map(String::as_str).collect();
    let ttl_model = gtk::StringList::new(&ttl_str_refs);

    let ttl_combo = adw::ComboRow::builder()
        .title(gettext("If Inactive For"))
        .subtitle(gettext("Automatically terminate sessions after inactivity"))
        .model(&ttl_model)
        .use_markup(false)
        .build();
    auto_terminate_group.add(&ttl_combo);

    page.add(&this_device_group);
    page.add(&terminate_others_group);
    page.add(&other_sessions_group);
    page.add(&auto_terminate_group);

    let this_device_rows = ManagedGroupRows::new();
    let other_session_rows = ManagedGroupRows::new();
    let total_sessions_count: Rc<Cell<usize>> = Rc::new(Cell::new(0));
    let ttl_loading: Rc<Cell<bool>> = Rc::new(Cell::new(true));
    let last_ttl_idx: Rc<Cell<u32>> = Rc::new(Cell::new(1));

    ttl_combo.connect_selected_notify(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        ttl_loading,
        #[strong]
        last_ttl_idx,
        move |combo| {
            if ttl_loading.get() {
                return;
            }
            let selected_idx = combo.selected();
            let Some(&(days, _)) = TTL_OPTIONS.get(selected_idx as usize) else {
                return;
            };
            let prev_idx = last_ttl_idx.get();
            let Some(client_id) = dialog.client_id() else {
                ttl_loading.set(true);
                combo.set_selected(prev_idx);
                ttl_loading.set(false);
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                combo,
                #[strong]
                ttl_loading,
                #[strong]
                last_ttl_idx,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .set_inactive_session_ttl(days)
                        .await
                    {
                        Ok(()) => {
                            last_ttl_idx.set(selected_idx);
                            dialog.show_toast(&gettext("Auto-termination period updated"));
                        }
                        Err(err) => {
                            ttl_loading.set(true);
                            combo.set_selected(prev_idx);
                            ttl_loading.set(false);
                            dialog.show_error_toast(
                                &gettext("Failed to update auto-termination period"),
                                &err,
                            );
                        }
                    }
                }
            ));
        }
    ));

    let refresh_ctx = DevicesRefreshContext {
        dialog: dialog.downgrade(),
        sessions_row: sessions_row.downgrade(),
        this_device_group: this_device_group.downgrade(),
        terminate_others_group: terminate_others_group.downgrade(),
        other_sessions_group: other_sessions_group.downgrade(),
        ttl_combo: ttl_combo.downgrade(),
        this_device_rows: this_device_rows.clone(),
        other_session_rows,
        total_sessions_count,
        ttl_loading,
        last_ttl_idx,
    };

    terminate_others_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        terminate_others_btn,
        #[strong]
        refresh_ctx,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };
            let ctx = refresh_ctx.clone();
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                terminate_others_btn,
                async move {
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Terminate All Other Sessions?"),
                        &gettext("This will log out all devices except this one."),
                        &gettext("Terminate All"),
                    )
                    .await;
                    if !confirmed {
                        return;
                    }

                    terminate_others_btn.set_sensitive(false);
                    match model::SettingsDomain::new(client_id)
                        .terminate_all_other_sessions()
                        .await
                    {
                        Ok(()) => {
                            dialog.show_toast(&gettext("All other sessions terminated"));
                            ctx.refresh().await;
                        }
                        Err(err) => {
                            dialog.show_error_toast(
                                &gettext("Failed to terminate other sessions"),
                                &err,
                            );
                        }
                    }
                    terminate_others_btn.set_sensitive(true);
                }
            ));
        }
    ));

    dialog.push_preferences_subpage(&gettext("Devices"), &page);

    this_device_rows.add_status_row(
        &this_device_group,
        &gettext("Loading active sessions…"),
        None,
    );

    utils::spawn(async move {
        refresh_ctx.refresh().await;
    });
}

#[derive(Clone)]
struct DevicesRefreshContext {
    dialog: glib::WeakRef<PreferencesDialog>,
    sessions_row: glib::WeakRef<adw::ActionRow>,
    this_device_group: glib::WeakRef<adw::PreferencesGroup>,
    terminate_others_group: glib::WeakRef<adw::PreferencesGroup>,
    other_sessions_group: glib::WeakRef<adw::PreferencesGroup>,
    ttl_combo: glib::WeakRef<adw::ComboRow>,
    this_device_rows: ManagedGroupRows,
    other_session_rows: ManagedGroupRows,
    total_sessions_count: Rc<Cell<usize>>,
    ttl_loading: Rc<Cell<bool>>,
    last_ttl_idx: Rc<Cell<u32>>,
}

impl DevicesRefreshContext {
    async fn refresh(&self) {
        let Some(dialog) = self.dialog.upgrade() else {
            return;
        };
        let Some(this_device_group) = self.this_device_group.upgrade() else {
            return;
        };
        let Some(client_id) = dialog.client_id() else {
            self.this_device_rows.clear(&this_device_group);
            self.this_device_rows
                .add_status_row(&this_device_group, &gettext("No active session"), None);
            dialog.show_toast(&gettext("No active session"));
            return;
        };

        let sessions = match model::SettingsDomain::new(client_id)
            .get_active_sessions()
            .await
        {
            Ok(sessions) => sessions,
            Err(err) => {
                self.this_device_rows.clear(&this_device_group);
                self.this_device_rows.add_status_row(
                    &this_device_group,
                    &gettext("Unable to load active sessions"),
                    None,
                );
                dialog.show_error_toast(&gettext("Failed to load active sessions"), &err);
                return;
            }
        };

        let Some(terminate_others_group) = self.terminate_others_group.upgrade() else {
            return;
        };
        let Some(other_sessions_group) = self.other_sessions_group.upgrade() else {
            return;
        };
        let Some(ttl_combo) = self.ttl_combo.upgrade() else {
            return;
        };

        self.this_device_rows.clear(&this_device_group);
        self.other_session_rows.clear(&other_sessions_group);

        self.total_sessions_count.set(sessions.sessions.len());
        if let Some(sessions_row) = self.sessions_row.upgrade() {
            update_sessions_row_subtitle(&sessions_row, sessions.sessions.len());
        }

        let (current_sessions, other_sessions): (Vec<_>, Vec<_>) =
            sessions.sessions.into_iter().partition(|s| s.is_current);

        for session in &current_sessions {
            populate_current_device_group(&this_device_group, &self.this_device_rows, session);
        }
        if current_sessions.is_empty() {
            self.this_device_rows.add_status_row(
                &this_device_group,
                &gettext("Current session information unavailable"),
                None,
            );
        }

        terminate_others_group.set_visible(!other_sessions.is_empty());

        if other_sessions.is_empty() {
            self.other_session_rows.add_status_row(
                &other_sessions_group,
                &gettext("No other active sessions"),
                None,
            );
        } else {
            for session in other_sessions {
                let expander = build_other_session_expander(&dialog, &session, self);
                self.other_session_rows.add(&other_sessions_group, &expander);
            }
        }

        self.ttl_loading.set(true);
        let ttl_idx = find_closest_ttl_index(sessions.inactive_session_ttl_days) as u32;
        self.last_ttl_idx.set(ttl_idx);
        ttl_combo.set_selected(ttl_idx);
        self.ttl_loading.set(false);
    }
}

fn populate_current_device_group(
    group: &adw::PreferencesGroup,
    tracked: &ManagedGroupRows,
    session: &tdlib::types::Session,
) {
    let device_title = if session.device_model.is_empty() {
        gettext("This Device")
    } else {
        session.device_model.clone()
    };
    let app_subtitle = join_non_empty(
        &[&session.application_name, &session.application_version],
        " ",
    );

    let header_row = adw::ActionRow::builder()
        .title(&device_title)
        .subtitle(&app_subtitle)
        .use_markup(false)
        .build();
    header_row.add_prefix(&gtk::Image::from_icon_name(session_type_icon(
        &session.r#type,
    )));
    tracked.add(group, &header_row);

    let system_text = join_non_empty(&[&session.platform, &session.system_version], " ");
    if !system_text.is_empty() {
        tracked.add(group, &build_property_row(&gettext("System"), &system_text));
    }
    if !session.ip_address.is_empty() {
        tracked.add(
            group,
            &build_property_row(&gettext("IP Address"), &session.ip_address),
        );
    }
    if !session.location.is_empty() {
        tracked.add(
            group,
            &build_property_row(&gettext("Location"), &session.location),
        );
    }

    let login_date = format_timestamp(session.log_in_date);
    tracked.add(
        group,
        &build_property_row(&gettext("Signed In"), &login_date),
    );
}

fn build_other_session_expander(
    dialog: &PreferencesDialog,
    session: &tdlib::types::Session,
    ctx: &DevicesRefreshContext,
) -> adw::ExpanderRow {
    let title = match (
        session.device_model.is_empty(),
        session.application_name.is_empty(),
    ) {
        (false, false) => format!("{} — {}", session.device_model, session.application_name),
        (false, true) => session.device_model.clone(),
        (true, false) => session.application_name.clone(),
        (true, true) => gettext("Unknown Device"),
    };

    let last_active = format_timestamp(session.last_active_date);
    let last_active_label = gettext_f("Active {date}", &[("date", &last_active)]);
    let subtitle = join_non_empty(
        &[&session.platform, &session.location, &last_active_label],
        " • ",
    );

    let expander = adw::ExpanderRow::builder()
        .title(&title)
        .subtitle(&subtitle)
        .use_markup(false)
        .build();
    expander.add_prefix(&gtk::Image::from_icon_name(session_type_icon(
        &session.r#type,
    )));

    let app_info = join_non_empty(
        &[&session.application_name, &session.application_version],
        " ",
    );
    let sys_info = join_non_empty(&[&session.platform, &session.system_version], " ");
    let app_sys = match (app_info.is_empty(), sys_info.is_empty()) {
        (false, false) => format!("{app_info} ({sys_info})"),
        (false, true) => app_info,
        (true, false) => sys_info,
        (true, true) => gettext("Unknown"),
    };
    expander.add_row(&build_property_row(&gettext("Application"), &app_sys));

    let login_date = format_timestamp(session.log_in_date);
    let login_label = gettext_f("Signed in {date}", &[("date", &login_date)]);
    let ip_login = join_non_empty(&[&session.ip_address, &login_label], " • ");
    expander.add_row(&build_property_row(
        &glib::markup_escape_text(&gettext("IP Address & Login Date")),
        &ip_login,
    ));

    let session_id = session.id;

    let calls_row = adw::SwitchRow::builder()
        .title(gettext("Accept Calls"))
        .active(session.can_accept_calls)
        .use_markup(false)
        .build();
    let calls_guard = Rc::new(Cell::new(false));
    calls_row.connect_active_notify(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        calls_guard,
        move |row| {
            if calls_guard.get() {
                return;
            }
            let active = row.is_active();
            let Some(client_id) = dialog.client_id() else {
                calls_guard.set(true);
                row.set_active(!active);
                calls_guard.set(false);
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                calls_guard,
                async move {
                    if let Err(err) = model::SettingsDomain::new(client_id)
                        .toggle_session_can_accept_calls(session_id, active)
                        .await
                    {
                        calls_guard.set(true);
                        row.set_active(!active);
                        calls_guard.set(false);
                        dialog.show_error_toast(&gettext("Failed to update call setting"), &err);
                    }
                }
            ));
        }
    ));
    expander.add_row(&calls_row);

    let secret_chats_row = adw::SwitchRow::builder()
        .title(gettext("Accept Secret Chats"))
        .active(session.can_accept_secret_chats)
        .use_markup(false)
        .build();
    let secret_guard = Rc::new(Cell::new(false));
    secret_chats_row.connect_active_notify(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        secret_guard,
        move |row| {
            if secret_guard.get() {
                return;
            }
            let active = row.is_active();
            let Some(client_id) = dialog.client_id() else {
                secret_guard.set(true);
                row.set_active(!active);
                secret_guard.set(false);
                dialog.show_toast(&gettext("No active session"));
                return;
            };

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                secret_guard,
                async move {
                    if let Err(err) = model::SettingsDomain::new(client_id)
                        .toggle_session_can_accept_secret_chats(session_id, active)
                        .await
                    {
                        secret_guard.set(true);
                        row.set_active(!active);
                        secret_guard.set(false);
                        dialog.show_error_toast(
                            &gettext("Failed to update secret chats setting"),
                            &err,
                        );
                    }
                }
            ));
        }
    ));
    expander.add_row(&secret_chats_row);

    let terminate_btn = adw::ButtonRow::builder()
        .title(gettext("Terminate Session"))
        .build();
    terminate_btn.add_css_class("destructive-action");

    let ctx_clone = ctx.clone();
    let device_display = title.clone();
    terminate_btn.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        expander,
        #[weak]
        terminate_btn,
        move |_| {
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("No active session"));
                return;
            };
            let ctx = ctx_clone.clone();
            let device_display = device_display.clone();
            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                expander,
                #[weak]
                terminate_btn,
                async move {
                    let body = gettext_f(
                        "Terminate the session on {device}?",
                        &[("device", &device_display)],
                    );
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Terminate Session?"),
                        &body,
                        &gettext("Terminate"),
                    )
                    .await;
                    if !confirmed {
                        return;
                    }

                    terminate_btn.set_sensitive(false);
                    match model::SettingsDomain::new(client_id)
                        .terminate_session(session_id)
                        .await
                    {
                        Ok(()) => {
                            if let Some(group) = ctx.other_sessions_group.upgrade() {
                                if ctx.other_session_rows.remove_widget(&group, &expander) {
                                    if let Some(term_group) = ctx.terminate_others_group.upgrade() {
                                        term_group.set_visible(false);
                                    }
                                    ctx.other_session_rows.add_status_row(
                                        &group,
                                        &gettext("No other active sessions"),
                                        None,
                                    );
                                }
                            }

                            let new_count = ctx.total_sessions_count.get().saturating_sub(1).max(1);
                            ctx.total_sessions_count.set(new_count);
                            if let Some(sessions_row) = ctx.sessions_row.upgrade() {
                                update_sessions_row_subtitle(&sessions_row, new_count);
                            }

                            dialog.show_toast(&gettext("Session terminated"));
                        }
                        Err(err) => {
                            terminate_btn.set_sensitive(true);
                            dialog.show_error_toast(&gettext("Failed to terminate session"), &err);
                        }
                    }
                }
            ));
        }
    ));
    expander.add_row(&terminate_btn);

    expander
}

fn find_closest_ttl_index(days: i32) -> usize {
    TTL_OPTIONS
        .iter()
        .enumerate()
        .min_by_key(|(_, &(opt_days, _))| (opt_days - days).abs())
        .map(|(idx, _)| idx)
        .unwrap_or(1)
}

fn session_type_icon(session_type: &tdlib::enums::SessionType) -> &'static str {
    use tdlib::enums::SessionType::*;

    match session_type {
        Android | Iphone => "phone-symbolic",
        Ipad => "tablet-symbolic",
        Brave | Chrome | Edge | Firefox | Opera | Safari | Vivaldi => "web-browser-symbolic",
        Xbox => "applications-games-symbolic",
        Apple | Linux | Mac | Ubuntu | Windows | Unknown => "computer-symbolic",
    }
}
