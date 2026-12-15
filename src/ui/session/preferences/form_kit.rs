use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::ui;
use crate::utils;

/// Tracks dynamically added rows on an `adw::PreferencesGroup` using weak references
/// so groups can be cleanly cleared and repopulated without manual `WeakRef` boilerplate.
#[derive(Clone, Default)]
pub(super) struct ManagedGroupRows {
    rows: Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>,
}

impl ManagedGroupRows {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn add(&self, group: &adw::PreferencesGroup, widget: &impl IsA<gtk::Widget>) {
        group.add(widget);
        self.rows
            .borrow_mut()
            .push(widget.upcast_ref::<gtk::Widget>().downgrade());
    }

    pub(super) fn clear(&self, group: &adw::PreferencesGroup) {
        let drained: Vec<_> = self.rows.borrow_mut().drain(..).collect();
        for weak in drained {
            if let Some(widget) = weak.upgrade() {
                group.remove(&widget);
            }
        }
    }

    pub(super) fn remove_widget(
        &self,
        group: &adw::PreferencesGroup,
        widget: &impl IsA<gtk::Widget>,
    ) -> bool {
        let target = widget.upcast_ref::<gtk::Widget>();
        group.remove(target);
        let mut rows = self.rows.borrow_mut();
        rows.retain(|w| w.upgrade().is_some_and(|item| &item != target));
        rows.is_empty()
    }

    pub(super) fn add_status_row(
        &self,
        group: &adw::PreferencesGroup,
        title: &str,
        subtitle: Option<&str>,
    ) -> adw::ActionRow {
        let builder = adw::ActionRow::builder()
            .title(title)
            .sensitive(false)
            .use_markup(false);
        let row = if let Some(subtitle) = subtitle {
            builder.subtitle(subtitle).build()
        } else {
            builder.build()
        };
        self.add(group, &row);
        row
    }
}

/// Tracks dynamically added `adw::PreferencesGroup`s on an `adw::PreferencesPage`
/// using weak references.
#[derive(Clone, Default)]
pub(super) struct ManagedPageGroups {
    groups: Rc<RefCell<Vec<glib::WeakRef<adw::PreferencesGroup>>>>,
}

impl ManagedPageGroups {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn add(&self, page: &adw::PreferencesPage, group: &adw::PreferencesGroup) {
        page.add(group);
        self.groups.borrow_mut().push(group.downgrade());
    }

    pub(super) fn clear(&self, page: &adw::PreferencesPage) {
        let drained: Vec<_> = self.groups.borrow_mut().drain(..).collect();
        for weak in drained {
            if let Some(group) = weak.upgrade() {
                page.remove(&group);
            }
        }
    }
}

/// Two-way binds an `adw::SwitchRow` to a boolean `gio::Settings` key while
/// suppressing feedback loops via `is_loading: Rc<Cell<bool>>`.
pub(super) fn bind_gsettings_switch(
    settings: &gio::Settings,
    key: &'static str,
    row: &adw::SwitchRow,
) {
    let is_loading = Rc::new(Cell::new(true));
    row.set_active(settings.boolean(key));
    is_loading.set(false);

    row.connect_active_notify(clone!(
        #[strong]
        settings,
        #[strong]
        is_loading,
        move |row| {
            if is_loading.get() {
                return;
            }
            let active = row.is_active();
            if settings.boolean(key) != active {
                if let Err(err) = settings.set_boolean(key, active) {
                    log::warn!("Failed to save GSettings key `{key}`: {err:?}");
                }
            }
        }
    ));

    settings.connect_changed(
        Some(key),
        clone!(
            #[weak]
            row,
            #[strong]
            is_loading,
            move |settings, _| {
                let target = settings.boolean(key);
                if row.is_active() != target {
                    is_loading.set(true);
                    row.set_active(target);
                    is_loading.set(false);
                }
            }
        ),
    );
}

/// Two-way binds an `adw::ComboRow` to a string `gio::Settings` key mapped
/// positionally through `keys`, suppressing feedback loops with `is_loading`.
pub(super) fn bind_gsettings_combo(
    settings: &gio::Settings,
    key: &'static str,
    row: &adw::ComboRow,
    keys: &'static [&'static str],
    default_index: u32,
) {
    let default_key = keys.get(default_index as usize).copied().unwrap_or("");
    let is_loading = Rc::new(Cell::new(true));
    row.set_selected(combo_index_for_key(
        keys,
        &settings.string(key),
        default_index,
    ));
    is_loading.set(false);

    row.connect_selected_notify(clone!(
        #[strong]
        settings,
        #[strong]
        is_loading,
        move |row| {
            if is_loading.get() {
                return;
            }
            let value = combo_key_for_index(keys, row.selected(), default_key);
            if settings.string(key) != value {
                if let Err(err) = settings.set_string(key, value) {
                    log::warn!("Failed to save GSettings key `{key}`: {err:?}");
                }
            }
        }
    ));

    settings.connect_changed(
        Some(key),
        clone!(
            #[weak]
            row,
            #[strong]
            is_loading,
            move |settings, _| {
                let target = combo_index_for_key(keys, &settings.string(key), default_index);
                if row.selected() != target {
                    is_loading.set(true);
                    row.set_selected(target);
                    is_loading.set(false);
                }
            }
        ),
    );
}

/// Two-way binds an `adw::SpinRow` to a clamped integer `gio::Settings` key.
pub(super) fn bind_gsettings_spin(
    settings: &gio::Settings,
    key: &'static str,
    row: &adw::SpinRow,
    min: i32,
    max: i32,
) {
    let is_loading = Rc::new(Cell::new(true));
    row.set_value(clamp_spin_value(settings.int(key) as f64, min, max) as f64);
    is_loading.set(false);

    row.connect_value_notify(clone!(
        #[strong]
        settings,
        #[strong]
        is_loading,
        move |row| {
            if is_loading.get() {
                return;
            }
            let value = clamp_spin_value(row.value(), min, max);
            if settings.int(key) != value {
                if let Err(err) = settings.set_int(key, value) {
                    log::warn!("Failed to save GSettings key `{key}`: {err:?}");
                }
            }
        }
    ));

    settings.connect_changed(
        Some(key),
        clone!(
            #[weak]
            row,
            #[strong]
            is_loading,
            move |settings, _| {
                let target = clamp_spin_value(settings.int(key) as f64, min, max) as f64;
                if (row.value() - target).abs() > f64::EPSILON {
                    is_loading.set(true);
                    row.set_value(target);
                    is_loading.set(false);
                }
            }
        ),
    );
}

/// Shows a destructive `adw::AlertDialog` confirmation prompt and resolves to
/// `true` only when the user activates the destructive action button.
pub(super) async fn confirm_destructive(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    confirm_label: &str,
) -> bool {
    let alert = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    alert.add_responses(&[("cancel", &gettext("Cancel")), ("confirm", confirm_label)]);
    alert.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    alert.choose_future(Some(parent)).await == "confirm"
}

/// Resolves a chat's display title from the in-memory session cache or TDLib.
pub(super) async fn resolve_chat_title(
    session: Option<&model::ClientStateSession>,
    client_id: i32,
    chat_id: i64,
) -> String {
    if chat_id == 0 {
        return gettext("None");
    }
    if let Some(title) = session
        .and_then(|s| s.try_chat(chat_id))
        .map(|c| c.title())
        .filter(|t| !t.is_empty())
    {
        return title;
    }
    match model::SettingsDomain::new(client_id).get_chat(chat_id).await {
        Ok(chat) if !chat.title.is_empty() => chat.title,
        _ => fallback_chat_title(chat_id),
    }
}

pub(super) fn cached_chat_title(
    session: Option<&model::ClientStateSession>,
    chat_id: i64,
) -> String {
    session
        .and_then(|s| s.try_chat(chat_id))
        .map(|c| c.title())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fallback_chat_title(chat_id))
}

pub(super) fn make_chat_avatar(
    session: &model::ClientStateSession,
    chat_id: i64,
    fallback_title: &str,
) -> ui::Avatar {
    let avatar = ui::Avatar::new();
    avatar.set_size(32);
    avatar.set_valign(gtk::Align::Center);
    if let Some(chat) = session.try_chat(chat_id) {
        avatar.set_item(Some(chat.upcast()));
    } else {
        avatar.set_custom_text(Some(fallback_title));
    }
    avatar
}

pub(super) fn resolve_chat_row_and_avatar(
    session: &model::ClientStateSession,
    client_id: i32,
    chat_id: i64,
    row: &adw::ActionRow,
    avatar: &ui::Avatar,
) {
    if session.try_chat(chat_id).is_some() {
        return;
    }

    utils::spawn(clone!(
        #[weak]
        session,
        #[weak]
        row,
        #[weak]
        avatar,
        async move {
            let title = resolve_chat_title(Some(&session), client_id, chat_id).await;
            if let Some(model_chat) = session.try_chat(chat_id) {
                row.set_title(&model_chat.title());
                avatar.set_item(Some(model_chat.upcast()));
            } else {
                row.set_title(&title);
                avatar.set_custom_text(Some(&title));
            }
        }
    ));
}

pub(super) fn set_entry_text_silently(row: &adw::EntryRow, text: &str) {
    if row.text() == text {
        return;
    }
    let had_apply = row.shows_apply_button();
    row.set_show_apply_button(false);
    row.set_text(text);
    row.set_show_apply_button(had_apply);
}

pub(super) fn combo_index_for_key(keys: &[&str], value: &str, default_index: u32) -> u32 {
    keys.iter()
        .position(|&k| k == value)
        .map(|i| i as u32)
        .unwrap_or(default_index)
}

pub(super) fn combo_key_for_index<'a>(
    keys: &'a [&'a str],
    index: u32,
    default_key: &'a str,
) -> &'a str {
    keys.get(index as usize).copied().unwrap_or(default_key)
}

pub(super) fn clamp_spin_value(raw: f64, min: i32, max: i32) -> i32 {
    (raw.round() as i32).clamp(min, max)
}

pub(super) fn fallback_chat_title(chat_id: i64) -> String {
    format!("Chat {chat_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_mapping_roundtrips_and_falls_back_to_default() {
        const KEYS: &[&str] = &["default", "light", "dark"];
        assert_eq!(combo_index_for_key(KEYS, "default", 0), 0);
        assert_eq!(combo_index_for_key(KEYS, "light", 0), 1);
        assert_eq!(combo_index_for_key(KEYS, "dark", 0), 2);
        assert_eq!(combo_index_for_key(KEYS, "unknown", 0), 0);

        assert_eq!(combo_key_for_index(KEYS, 0, "default"), "default");
        assert_eq!(combo_key_for_index(KEYS, 1, "default"), "light");
        assert_eq!(combo_key_for_index(KEYS, 2, "default"), "dark");
        assert_eq!(combo_key_for_index(KEYS, 99, "default"), "default");
    }

    #[test]
    fn spin_value_rounds_and_clamps() {
        assert_eq!(clamp_spin_value(50.0, 75, 160), 75);
        assert_eq!(clamp_spin_value(99.6, 75, 160), 100);
        assert_eq!(clamp_spin_value(180.4, 75, 160), 160);
    }

    #[test]
    fn fallback_chat_title_formats_id() {
        assert_eq!(fallback_chat_title(12345), "Chat 12345");
        assert_eq!(fallback_chat_title(-100999), "Chat -100999");
    }
}
