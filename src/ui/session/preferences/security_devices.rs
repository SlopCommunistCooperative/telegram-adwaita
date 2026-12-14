use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::i18n::{gettext_f, ngettext_f};
use crate::utils;

use super::PreferencesDialog;

type WidgetWeakList = Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>;
type GroupWeakList = Rc<RefCell<Vec<glib::WeakRef<adw::PreferencesGroup>>>>;

const TTL_OPTIONS: &[(i32, &str)] = &[
    (7, "1 Week"),
    (30, "1 Month"),
    (90, "3 Months"),
    (180, "6 Months"),
    (365, "1 Year"),
];

pub(super) fn build_security_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Security & Devices")))
        .build();

    let sessions_row = adw::ActionRow::builder()
        .title(gettext("Active Sessions"))
        .subtitle(gettext("Loading…"))
        .activatable(true)
        .use_markup(false)
        .build();
    sessions_row.add_prefix(&gtk::Image::from_icon_name("computer-symbolic"));
    sessions_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    let two_factor_row = adw::ActionRow::builder()
        .title(gettext("Two-Step Verification"))
        .subtitle(gettext("Loading…"))
        .activatable(true)
        .use_markup(false)
        .build();
    two_factor_row.add_prefix(&gtk::Image::from_icon_name("dialog-password-symbolic"));
    two_factor_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    group.add(&sessions_row);
    group.add(&two_factor_row);

    load_sessions_summary(dialog, &sessions_row);
    load_password_summary(dialog, &two_factor_row);

    sessions_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        sessions_row,
        move |_| {
            open_devices_subpage(&dialog, &sessions_row);
        }
    ));

    two_factor_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        move |_| {
            open_two_factor_subpage(&dialog, &two_factor_row);
        }
    ));

    group
}

fn load_sessions_summary(dialog: &PreferencesDialog, sessions_row: &adw::ActionRow) {
    let Some(client_id) = dialog.client_id() else {
        sessions_row.set_subtitle(&gettext("Unavailable"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        sessions_row,
        async move {
            match tdlib::functions::get_active_sessions(client_id).await {
                Ok(tdlib::enums::Sessions::Sessions(sessions)) => {
                    update_sessions_row_subtitle(&sessions_row, sessions.sessions.len());
                }
                Err(err) => {
                    log::warn!("Failed to load active sessions count: {err:?}");
                    sessions_row.set_subtitle(&gettext("Unable to load sessions"));
                }
            }
        }
    ));
}

fn load_password_summary(dialog: &PreferencesDialog, two_factor_row: &adw::ActionRow) {
    let Some(client_id) = dialog.client_id() else {
        two_factor_row.set_subtitle(&gettext("Unavailable"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        two_factor_row,
        async move {
            match tdlib::functions::get_password_state(client_id).await {
                Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                    update_two_factor_row_subtitle(&two_factor_row, &state);
                }
                Err(err) => {
                    log::warn!("Failed to load password state: {err:?}");
                    two_factor_row.set_subtitle(&gettext("Unable to load status"));
                }
            }
        }
    ));
}

fn update_sessions_row_subtitle(row: &adw::ActionRow, count: usize) {
    let n = count as u32;
    let text = ngettext_f(
        "{n} active session",
        "{n} active sessions",
        n,
        &[("n", &count.to_string())],
    );
    row.set_subtitle(&text);
}

fn update_two_factor_row_subtitle(row: &adw::ActionRow, state: &tdlib::types::PasswordState) {
    let text = if state.recovery_email_address_code_info.is_some() {
        if state.has_password {
            gettext("Enabled • Email confirmation pending")
        } else {
            gettext("Off • Email confirmation pending")
        }
    } else if state.has_password {
        gettext("Enabled")
    } else {
        gettext("Off")
    };
    row.set_subtitle(&text);
}

async fn confirm_destructive_action(
    dialog: &PreferencesDialog,
    heading: &str,
    body: &str,
    confirm_label: &str,
) -> bool {
    let alert = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    alert.add_responses(&[("cancel", &gettext("Cancel")), ("confirm", confirm_label)]);
    alert.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    alert.choose_future(Some(dialog)).await == "confirm"
}

fn open_devices_subpage(dialog: &PreferencesDialog, sessions_row: &adw::ActionRow) {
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

    let this_device_rows: WidgetWeakList = Rc::new(RefCell::new(Vec::new()));
    let other_session_rows: WidgetWeakList = Rc::new(RefCell::new(Vec::new()));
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
                    match tdlib::functions::set_inactive_session_ttl(days, client_id).await {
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
        other_session_rows: other_session_rows.clone(),
        total_sessions_count: total_sessions_count.clone(),
        ttl_loading: ttl_loading.clone(),
        last_ttl_idx: last_ttl_idx.clone(),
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
                    let confirmed = confirm_destructive_action(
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
                    match tdlib::functions::terminate_all_other_sessions(client_id).await {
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

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading active sessions…"))
        .sensitive(false)
        .use_markup(false)
        .build();
    this_device_group.add(&loading_row);
    this_device_rows
        .borrow_mut()
        .push(loading_row.upcast::<gtk::Widget>().downgrade());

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
    this_device_rows: WidgetWeakList,
    other_session_rows: WidgetWeakList,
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
            clear_group_rows(&this_device_group, &self.this_device_rows);
            add_status_row(
                &this_device_group,
                &self.this_device_rows,
                &gettext("No active session"),
            );
            dialog.show_toast(&gettext("No active session"));
            return;
        };

        let sessions = match tdlib::functions::get_active_sessions(client_id).await {
            Ok(tdlib::enums::Sessions::Sessions(sessions)) => sessions,
            Err(err) => {
                clear_group_rows(&this_device_group, &self.this_device_rows);
                add_status_row(
                    &this_device_group,
                    &self.this_device_rows,
                    &gettext("Unable to load active sessions"),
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

        clear_group_rows(&this_device_group, &self.this_device_rows);
        clear_group_rows(&other_sessions_group, &self.other_session_rows);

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
            add_status_row(
                &this_device_group,
                &self.this_device_rows,
                &gettext("Current session information unavailable"),
            );
        }

        terminate_others_group.set_visible(!other_sessions.is_empty());

        if other_sessions.is_empty() {
            add_status_row(
                &other_sessions_group,
                &self.other_session_rows,
                &gettext("No other active sessions"),
            );
        } else {
            for session in other_sessions {
                let expander = build_other_session_expander(&dialog, &session, self);
                other_sessions_group.add(&expander);
                self.other_session_rows
                    .borrow_mut()
                    .push(expander.upcast::<gtk::Widget>().downgrade());
            }
        }

        self.ttl_loading.set(true);
        let ttl_idx = find_closest_ttl_index(sessions.inactive_session_ttl_days) as u32;
        self.last_ttl_idx.set(ttl_idx);
        ttl_combo.set_selected(ttl_idx);
        self.ttl_loading.set(false);
    }
}

fn clear_group_rows(group: &adw::PreferencesGroup, tracked: &WidgetWeakList) {
    let weak_widgets: Vec<glib::WeakRef<gtk::Widget>> = tracked.borrow_mut().drain(..).collect();
    for weak in weak_widgets {
        if let Some(widget) = weak.upgrade() {
            group.remove(&widget);
        }
    }
}

fn add_status_row(group: &adw::PreferencesGroup, tracked: &WidgetWeakList, title: &str) {
    let row = adw::ActionRow::builder()
        .title(title)
        .sensitive(false)
        .use_markup(false)
        .build();
    group.add(&row);
    tracked
        .borrow_mut()
        .push(row.upcast::<gtk::Widget>().downgrade());
}

fn populate_current_device_group(
    group: &adw::PreferencesGroup,
    tracked: &WidgetWeakList,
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
    group.add(&header_row);
    tracked
        .borrow_mut()
        .push(header_row.upcast::<gtk::Widget>().downgrade());

    let system_text = join_non_empty(&[&session.platform, &session.system_version], " ");
    if !system_text.is_empty() {
        let row = build_property_row(&gettext("System"), &system_text);
        group.add(&row);
        tracked
            .borrow_mut()
            .push(row.upcast::<gtk::Widget>().downgrade());
    }

    if !session.ip_address.is_empty() {
        let row = build_property_row(&gettext("IP Address"), &session.ip_address);
        group.add(&row);
        tracked
            .borrow_mut()
            .push(row.upcast::<gtk::Widget>().downgrade());
    }

    if !session.location.is_empty() {
        let row = build_property_row(&gettext("Location"), &session.location);
        group.add(&row);
        tracked
            .borrow_mut()
            .push(row.upcast::<gtk::Widget>().downgrade());
    }

    let login_date = format_timestamp(session.log_in_date);
    let login_row = build_property_row(&gettext("Signed In"), &login_date);
    group.add(&login_row);
    tracked
        .borrow_mut()
        .push(login_row.upcast::<gtk::Widget>().downgrade());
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
                    if let Err(err) = tdlib::functions::toggle_session_can_accept_calls(
                        session_id, active, client_id,
                    )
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
                    if let Err(err) = tdlib::functions::toggle_session_can_accept_secret_chats(
                        session_id, active, client_id,
                    )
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
                    let confirmed = confirm_destructive_action(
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
                    match tdlib::functions::terminate_session(session_id, client_id).await {
                        Ok(()) => {
                            if let Some(group) = ctx.other_sessions_group.upgrade() {
                                let expander_widget: gtk::Widget = expander.upcast();
                                group.remove(&expander_widget);
                                ctx.other_session_rows.borrow_mut().retain(|w| {
                                    w.upgrade().is_some_and(|widget| widget != expander_widget)
                                });

                                let is_empty = ctx
                                    .other_session_rows
                                    .borrow()
                                    .iter()
                                    .all(|w| w.upgrade().is_none());
                                if is_empty {
                                    if let Some(term_group) = ctx.terminate_others_group.upgrade() {
                                        term_group.set_visible(false);
                                    }
                                    add_status_row(
                                        &group,
                                        &ctx.other_session_rows,
                                        &gettext("No other active sessions"),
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

fn open_two_factor_subpage(dialog: &PreferencesDialog, two_factor_row: &adw::ActionRow) {
    let page = adw::PreferencesPage::new();
    let groups: GroupWeakList = Rc::new(RefCell::new(Vec::new()));

    let loading_group = adw::PreferencesGroup::new();
    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading two-step verification status…"))
        .sensitive(false)
        .use_markup(false)
        .build();
    loading_group.add(&loading_row);
    page.add(&loading_group);
    groups.borrow_mut().push(loading_group.downgrade());

    dialog.push_preferences_subpage(&gettext("Two-Step Verification"), &page);

    let Some(client_id) = dialog.client_id() else {
        clear_two_factor_groups(&page, &groups);
        let unavailable_group = adw::PreferencesGroup::new();
        let unavailable_row = adw::ActionRow::builder()
            .title(gettext("No active session"))
            .sensitive(false)
            .use_markup(false)
            .build();
        unavailable_group.add(&unavailable_row);
        page.add(&unavailable_group);
        groups.borrow_mut().push(unavailable_group.downgrade());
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
            match tdlib::functions::get_password_state(client_id).await {
                Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                    populate_two_factor_page(&dialog, &two_factor_row, &page, &groups, &state);
                }
                Err(err) => {
                    clear_two_factor_groups(&page, &groups);
                    let err_group = adw::PreferencesGroup::new();
                    let err_row = adw::ActionRow::builder()
                        .title(gettext("Unable to load two-step verification status"))
                        .subtitle(&err.message)
                        .sensitive(false)
                        .use_markup(false)
                        .build();
                    err_group.add(&err_row);
                    page.add(&err_group);
                    groups.borrow_mut().push(err_group.downgrade());
                    dialog.show_error_toast(
                        &gettext("Failed to load two-step verification status"),
                        &err,
                    );
                }
            }
        }
    ));
}

fn clear_two_factor_groups(page: &adw::PreferencesPage, groups: &GroupWeakList) {
    let old_groups: Vec<glib::WeakRef<adw::PreferencesGroup>> =
        groups.borrow_mut().drain(..).collect();
    for weak_group in old_groups {
        if let Some(group) = weak_group.upgrade() {
            page.remove(&group);
        }
    }
}

fn populate_two_factor_page(
    dialog: &PreferencesDialog,
    two_factor_row: &adw::ActionRow,
    page: &adw::PreferencesPage,
    groups: &GroupWeakList,
    state: &tdlib::types::PasswordState,
) {
    clear_two_factor_groups(page, groups);

    update_two_factor_row_subtitle(two_factor_row, state);

    let status_group = build_two_factor_status_group(state);
    page.add(&status_group);
    groups.borrow_mut().push(status_group.downgrade());

    if let Some(code_info) = &state.recovery_email_address_code_info {
        let confirm_group =
            build_confirm_email_group(dialog, two_factor_row, page, groups, code_info);
        page.add(&confirm_group);
        groups.borrow_mut().push(confirm_group.downgrade());
    }

    if !state.has_password {
        let enable_group = build_enable_password_group(dialog, two_factor_row, page, groups);
        page.add(&enable_group);
        groups.borrow_mut().push(enable_group.downgrade());
    } else {
        let change_group = build_change_password_group(dialog, two_factor_row, page, groups, state);
        page.add(&change_group);
        groups.borrow_mut().push(change_group.downgrade());

        let recovery_group = build_recovery_email_group(dialog, two_factor_row, page, groups);
        page.add(&recovery_group);
        groups.borrow_mut().push(recovery_group.downgrade());

        let disable_group = build_disable_password_group(dialog, two_factor_row, page, groups);
        page.add(&disable_group);
        groups.borrow_mut().push(disable_group.downgrade());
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
    groups: &GroupWeakList,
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
                    match tdlib::functions::check_recovery_email_address_code(code, client_id).await
                    {
                        Ok(tdlib::enums::PasswordState::PasswordState(new_state)) => {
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
    groups: &GroupWeakList,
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
                    match tdlib::functions::set_password(
                        String::new(),
                        new_pw,
                        hint,
                        set_email,
                        email,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::PasswordState::PasswordState(new_state)) => {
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
    groups: &GroupWeakList,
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
                    match tdlib::functions::set_password(
                        old_pw,
                        new_pw,
                        hint,
                        false,
                        String::new(),
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::PasswordState::PasswordState(new_state)) => {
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
    groups: &GroupWeakList,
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
                    match tdlib::functions::set_recovery_email_address(pw, email, client_id).await {
                        Ok(tdlib::enums::PasswordState::PasswordState(new_state)) => {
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
    groups: &GroupWeakList,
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
                    let confirmed = confirm_destructive_action(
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
                    match tdlib::functions::set_password(
                        old_pw,
                        String::new(),
                        String::new(),
                        false,
                        String::new(),
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::PasswordState::PasswordState(new_state)) => {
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

fn build_property_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    row.add_css_class("property");
    row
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

fn format_timestamp(timestamp: i32) -> String {
    if timestamp <= 0 {
        return gettext("Unknown");
    }

    let Ok(dt) = glib::DateTime::from_unix_utc(i64::from(timestamp)).and_then(|t| t.to_local())
    else {
        return gettext("Unknown");
    };

    if let Ok(now) = glib::DateTime::now_local() {
        let same_year = dt.year() == now.year();
        if same_year && dt.day_of_year() == now.day_of_year() {
            if let Ok(time_str) = dt.format("%H:%M") {
                return gettext_f("Today, {time}", &[("time", time_str.as_str())]);
            }
        }
        if let Ok(yesterday) = now.add_days(-1) {
            if dt.year() == yesterday.year() && dt.day_of_year() == yesterday.day_of_year() {
                if let Ok(time_str) = dt.format("%H:%M") {
                    return gettext_f("Yesterday, {time}", &[("time", time_str.as_str())]);
                }
            }
        }
        let fmt = if same_year {
            "%d %b, %H:%M"
        } else {
            "%d %b %Y, %H:%M"
        };
        if let Ok(formatted) = dt.format(fmt) {
            return formatted.to_string();
        }
    }

    dt.format("%Y-%m-%d %H:%M")
        .map(|s| s.to_string())
        .unwrap_or_else(|_| gettext("Unknown"))
}

fn join_non_empty(parts: &[&str], sep: &str) -> String {
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}
