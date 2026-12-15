mod devices;
mod two_factor;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::i18n::{gettext_f, ngettext_f};
use crate::model;
use crate::utils;

use super::PreferencesDialog;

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
            devices::open_devices_subpage(&dialog, &sessions_row);
        }
    ));

    two_factor_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        two_factor_row,
        move |_| {
            two_factor::open_two_factor_subpage(&dialog, &two_factor_row);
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
            match model::SettingsDomain::new(client_id)
                .get_active_sessions()
                .await
            {
                Ok(sessions) => {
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
            match model::SettingsDomain::new(client_id)
                .get_password_state()
                .await
            {
                Ok(state) => {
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

pub(super) fn update_sessions_row_subtitle(row: &adw::ActionRow, count: usize) {
    let n = count as u32;
    let text = ngettext_f(
        "{n} active session",
        "{n} active sessions",
        n,
        &[("n", &count.to_string())],
    );
    row.set_subtitle(&text);
}

pub(super) fn update_two_factor_row_subtitle(
    row: &adw::ActionRow,
    state: &tdlib::types::PasswordState,
) {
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

pub(super) fn build_property_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    row.add_css_class("property");
    row
}

pub(super) fn format_timestamp(timestamp: i32) -> String {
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

pub(super) fn join_non_empty(parts: &[&str], sep: &str) -> String {
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}
