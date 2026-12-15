use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::model;
use crate::utils;

use super::PreferencesDialog;

const DEFAULT_SOCKS5_PORT: f64 = 1080.0;
const DEFAULT_HTTP_PORT: f64 = 8080.0;
const DEFAULT_MTPROTO_PORT: f64 = 443.0;
const TEST_TIMEOUT_SECONDS: f64 = 10.0;

#[derive(Clone)]
struct ProxySettingsView {
    dialog: glib::WeakRef<PreferencesDialog>,
    summary_row: glib::WeakRef<adw::ActionRow>,
    use_proxy_switch: glib::WeakRef<adw::SwitchRow>,
    saved_group: glib::WeakRef<adw::PreferencesGroup>,
    saved_rows: Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>,
    cached_proxies: Rc<RefCell<Vec<tdlib::types::AddedProxy>>>,
    last_proxy_id: Rc<Cell<Option<i32>>>,
    is_refreshing: Rc<Cell<bool>>,
    refresh_generation: Rc<Cell<u64>>,
}

pub(super) fn build_proxy_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Network & Proxy")))
        .build();

    let summary_row = adw::ActionRow::builder()
        .title(gettext("Proxy Settings"))
        .subtitle(gettext("Loading…"))
        .activatable(true)
        .use_markup(false)
        .build();
    summary_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    summary_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        summary_row,
        move |_| {
            open_proxy_settings_subpage(&dialog, &summary_row);
        }
    ));

    group.add(&summary_row);
    update_summary_row(dialog, &summary_row);

    group
}

fn proxy_type_label(proxy_type: &tdlib::enums::ProxyType) -> String {
    match proxy_type {
        tdlib::enums::ProxyType::Socks5(_) => gettext("SOCKS5"),
        tdlib::enums::ProxyType::Http(_) => gettext("HTTP"),
        tdlib::enums::ProxyType::Mtproto(_) => gettext("MTProto"),
    }
}

fn proxy_type_index(proxy_type: &tdlib::enums::ProxyType) -> u32 {
    match proxy_type {
        tdlib::enums::ProxyType::Socks5(_) => 0,
        tdlib::enums::ProxyType::Http(_) => 1,
        tdlib::enums::ProxyType::Mtproto(_) => 2,
    }
}

fn default_port_for_type(index: u32) -> f64 {
    match index {
        1 => DEFAULT_HTTP_PORT,
        2 => DEFAULT_MTPROTO_PORT,
        _ => DEFAULT_SOCKS5_PORT,
    }
}

fn format_summary_subtitle(proxies: &[tdlib::types::AddedProxy]) -> String {
    let count = proxies.len();
    if let Some(active) = proxies.iter().find(|p| p.is_enabled) {
        let type_label = proxy_type_label(&active.proxy.r#type);
        if count > 1 {
            crate::gettext_fmt!(
                "Active: {}:{} ({}) · {} saved",
                active.proxy.server,
                active.proxy.port,
                type_label,
                count
            )
        } else {
            crate::gettext_fmt!(
                "Active: {}:{} ({})",
                active.proxy.server,
                active.proxy.port,
                type_label
            )
        }
    } else if count == 0 {
        gettext("Disabled")
    } else {
        crate::gettext_fmt!("Disabled · {} saved", count)
    }
}

fn update_summary_row(dialog: &PreferencesDialog, summary_row: &adw::ActionRow) {
    let Some(client_id) = dialog.client_id() else {
        summary_row.set_subtitle(&gettext("Unavailable"));
        return;
    };

    utils::spawn(glib::clone!(
        #[weak]
        summary_row,
        async move {
            match model::SettingsDomain::new(client_id).get_proxies().await {
                Ok(added) => {
                    summary_row.set_subtitle(&format_summary_subtitle(&added.proxies));
                }
                Err(err) => {
                    log::warn!("Failed to load proxies summary: {err:?}");
                    summary_row.set_subtitle(&gettext("Unavailable"));
                }
            }
        }
    ));
}

fn pick_preferred_proxy_id(
    proxies: &[tdlib::types::AddedProxy],
    preferred_id: Option<i32>,
) -> Option<i32> {
    if let Some(id) = preferred_id {
        if proxies.iter().any(|p| p.id == id) {
            return Some(id);
        }
    }
    if let Some(active) = proxies.iter().find(|p| p.is_enabled) {
        return Some(active.id);
    }
    proxies
        .iter()
        .max_by_key(|p| p.last_used_date)
        .map(|p| p.id)
}

fn open_proxy_settings_subpage(dialog: &PreferencesDialog, summary_row: &adw::ActionRow) {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Proxy Settings"))
        .build();

    let connection_group = adw::PreferencesGroup::builder()
        .title(gettext("Connection"))
        .build();

    let use_proxy_switch = adw::SwitchRow::builder()
        .title(gettext("Use Proxy"))
        .subtitle(gettext("Route Telegram traffic through a proxy server"))
        .build();

    let add_proxy_row = adw::ButtonRow::builder()
        .title(gettext("Add Proxy"))
        .start_icon_name("list-add-symbolic")
        .build();

    connection_group.add(&use_proxy_switch);
    connection_group.add(&add_proxy_row);

    let saved_group = adw::PreferencesGroup::builder()
        .title(gettext("Saved Proxies"))
        .build();

    page.add(&connection_group);
    page.add(&saved_group);

    let view = ProxySettingsView {
        dialog: dialog.downgrade(),
        summary_row: summary_row.downgrade(),
        use_proxy_switch: use_proxy_switch.downgrade(),
        saved_group: saved_group.downgrade(),
        saved_rows: Rc::new(RefCell::new(Vec::new())),
        cached_proxies: Rc::new(RefCell::new(Vec::new())),
        last_proxy_id: Rc::new(Cell::new(None)),
        is_refreshing: Rc::new(Cell::new(false)),
        refresh_generation: Rc::new(Cell::new(0)),
    };

    let on_changed: Rc<dyn Fn()> = {
        let view = view.clone();
        Rc::new(move || {
            refresh_proxy_settings(&view);
        })
    };

    use_proxy_switch.connect_active_notify({
        let view = view.clone();
        move |switch| {
            if view.is_refreshing.get() {
                return;
            }
            let Some(dialog) = view.dialog.upgrade() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                view.is_refreshing.set(true);
                switch.set_active(false);
                view.is_refreshing.set(false);
                return;
            };

            let enable = switch.is_active();
            if enable {
                let target_id = {
                    let proxies = view.cached_proxies.borrow();
                    pick_preferred_proxy_id(&proxies, view.last_proxy_id.get())
                };
                let Some(proxy_id) = target_id else {
                    view.is_refreshing.set(true);
                    switch.set_active(false);
                    view.is_refreshing.set(false);
                    dialog.show_toast(&gettext("Add a proxy server first"));
                    return;
                };

                switch.set_sensitive(false);
                let view = view.clone();
                utils::spawn(async move {
                    let res = model::SettingsDomain::new(client_id)
                        .enable_proxy(proxy_id)
                        .await;
                    if let Some(dialog) = view.dialog.upgrade() {
                        match res {
                            Ok(()) => {
                                view.last_proxy_id.set(Some(proxy_id));
                                dialog.show_toast(&gettext("Proxy enabled"));
                            }
                            Err(err) => {
                                dialog.show_error_toast(&gettext("Failed to enable proxy"), &err);
                            }
                        }
                    }
                    if let Some(sw) = view.use_proxy_switch.upgrade() {
                        sw.set_sensitive(true);
                    }
                    refresh_proxy_settings(&view);
                });
            } else {
                switch.set_sensitive(false);
                let view = view.clone();
                utils::spawn(async move {
                    let res = model::SettingsDomain::new(client_id).disable_proxy().await;
                    if let Some(dialog) = view.dialog.upgrade() {
                        match res {
                            Ok(()) => {
                                dialog.show_toast(&gettext("Proxy disabled"));
                            }
                            Err(err) => {
                                dialog.show_error_toast(&gettext("Failed to disable proxy"), &err);
                            }
                        }
                    }
                    if let Some(sw) = view.use_proxy_switch.upgrade() {
                        sw.set_sensitive(true);
                    }
                    refresh_proxy_settings(&view);
                });
            }
        }
    });

    add_proxy_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            open_proxy_form_subpage(&dialog, None, on_changed.clone());
        }
    ));

    dialog.push_preferences_subpage(&gettext("Proxy Settings"), &page);
    refresh_proxy_settings(&view);
}

fn clear_saved_rows(view: &ProxySettingsView) {
    let drained: Vec<_> = view.saved_rows.borrow_mut().drain(..).collect();
    let Some(saved_group) = view.saved_group.upgrade() else {
        return;
    };
    for weak in drained {
        if let Some(widget) = weak.upgrade() {
            saved_group.remove(&widget);
        }
    }
}

fn refresh_proxy_settings(view: &ProxySettingsView) {
    let Some(dialog) = view.dialog.upgrade() else {
        return;
    };
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let gen = view.refresh_generation.get().wrapping_add(1);
    view.refresh_generation.set(gen);

    let view = view.clone();
    utils::spawn(async move {
        let result = model::SettingsDomain::new(client_id).get_proxies().await;
        if view.refresh_generation.get() != gen {
            return;
        }
        let Some(dialog) = view.dialog.upgrade() else {
            return;
        };

        match result {
            Ok(added) => {
                let proxies = added.proxies;
                if let Some(summary_row) = view.summary_row.upgrade() {
                    summary_row.set_subtitle(&format_summary_subtitle(&proxies));
                }

                let active_id = proxies.iter().find(|p| p.is_enabled).map(|p| p.id);
                if let Some(id) = active_id {
                    view.last_proxy_id.set(Some(id));
                } else if view
                    .last_proxy_id
                    .get()
                    .is_some_and(|id| !proxies.iter().any(|p| p.id == id))
                {
                    view.last_proxy_id
                        .set(pick_preferred_proxy_id(&proxies, None));
                }

                if let Some(use_proxy_switch) = view.use_proxy_switch.upgrade() {
                    view.is_refreshing.set(true);
                    use_proxy_switch.set_active(active_id.is_some());
                    view.is_refreshing.set(false);
                }

                *view.cached_proxies.borrow_mut() = proxies.clone();
                clear_saved_rows(&view);

                let Some(saved_group) = view.saved_group.upgrade() else {
                    return;
                };

                if proxies.is_empty() {
                    let empty_row = adw::ActionRow::builder()
                        .title(gettext("No Saved Proxies"))
                        .subtitle(gettext(
                            "Add a SOCKS5, HTTP, or MTProto proxy server to get started.",
                        ))
                        .sensitive(false)
                        .use_markup(false)
                        .build();
                    saved_group.add(&empty_row);
                    view.saved_rows
                        .borrow_mut()
                        .push(empty_row.upcast::<gtk::Widget>().downgrade());
                } else {
                    for added_proxy in proxies {
                        let row = build_saved_proxy_row(&view, added_proxy, client_id, gen);
                        saved_group.add(&row);
                        view.saved_rows
                            .borrow_mut()
                            .push(row.upcast::<gtk::Widget>().downgrade());
                    }
                }
            }
            Err(err) => {
                dialog.show_error_toast(&gettext("Failed to load proxies"), &err);
            }
        }
    });
}

fn build_saved_proxy_row(
    view: &ProxySettingsView,
    added: tdlib::types::AddedProxy,
    client_id: i32,
    gen: u64,
) -> adw::ActionRow {
    let type_label = proxy_type_label(&added.proxy.r#type);
    let title = format!("{}:{}", added.proxy.server, added.proxy.port);
    let initial_subtitle = format!("{} · {}", type_label, gettext("Checking…"));

    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(&initial_subtitle)
        .use_markup(false)
        .build();

    if added.is_enabled {
        let active_icon = gtk::Image::from_icon_name("object-select-symbolic");
        active_icon.add_css_class("accent");
        active_icon.set_tooltip_text(Some(&gettext("Currently active proxy")));
        row.add_prefix(&active_icon);
    } else {
        let server_icon = gtk::Image::from_icon_name("network-server-symbolic");
        server_icon.add_css_class("dim-label");
        row.add_prefix(&server_icon);
    }

    if added.is_enabled {
        let active_label = gtk::Label::builder()
            .label(gettext("Active"))
            .valign(gtk::Align::Center)
            .build();
        active_label.add_css_class("accent");
        active_label.add_css_class("caption");
        active_label.set_margin_end(6);
        row.add_suffix(&active_label);
    } else {
        let use_button = gtk::Button::builder()
            .label(gettext("Use"))
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Enable this proxy"))
            .build();
        use_button.add_css_class("flat");

        let proxy_id = added.id;
        let view_clone = view.clone();
        use_button.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            let view = view_clone.clone();
            utils::spawn(glib::clone!(
                #[weak]
                btn,
                async move {
                    match model::SettingsDomain::new(client_id)
                        .enable_proxy(proxy_id)
                        .await
                    {
                        Ok(()) => {
                            view.last_proxy_id.set(Some(proxy_id));
                            if let Some(dialog) = view.dialog.upgrade() {
                                dialog.show_toast(&gettext("Proxy enabled"));
                            }
                            refresh_proxy_settings(&view);
                        }
                        Err(err) => {
                            btn.set_sensitive(true);
                            if let Some(dialog) = view.dialog.upgrade() {
                                dialog.show_error_toast(&gettext("Failed to enable proxy"), &err);
                            }
                        }
                    }
                }
            ));
        });
        row.add_suffix(&use_button);
    }

    let ping_button = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Ping proxy"))
        .build();
    ping_button.add_css_class("flat");

    let proxy_for_ping = added.proxy.clone();
    let type_label_clone = type_label.clone();
    let generation_ref = view.refresh_generation.clone();
    ping_button.connect_clicked(glib::clone!(
        #[weak]
        row,
        move |btn| {
            let current_gen = generation_ref.get();
            spawn_ping_row(
                &row,
                Some(btn),
                proxy_for_ping.clone(),
                type_label_clone.clone(),
                client_id,
                &generation_ref,
                current_gen,
            );
        }
    ));
    row.add_suffix(&ping_button);

    let edit_button = gtk::Button::builder()
        .icon_name("document-edit-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Edit proxy"))
        .build();
    edit_button.add_css_class("flat");
    let added_for_edit = added.clone();
    let view_for_edit = view.clone();
    edit_button.connect_clicked(move |_| {
        let Some(dialog) = view_for_edit.dialog.upgrade() else {
            return;
        };
        let on_saved: Rc<dyn Fn()> = {
            let view = view_for_edit.clone();
            Rc::new(move || refresh_proxy_settings(&view))
        };
        open_proxy_form_subpage(&dialog, Some(added_for_edit.clone()), on_saved);
    });
    row.add_suffix(&edit_button);

    let delete_button = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Delete proxy"))
        .build();
    delete_button.add_css_class("flat");
    let view_for_delete = view.clone();
    let added_for_delete = added.clone();
    delete_button.connect_clicked(move |_| {
        confirm_remove_proxy(&view_for_delete, &added_for_delete);
    });
    row.add_suffix(&delete_button);

    spawn_ping_row(
        &row,
        None,
        added.proxy,
        type_label,
        client_id,
        &view.refresh_generation,
        gen,
    );

    row
}

fn spawn_ping_row(
    row: &adw::ActionRow,
    button: Option<&gtk::Button>,
    proxy: tdlib::types::Proxy,
    type_label: String,
    client_id: i32,
    generation_cell: &Rc<Cell<u64>>,
    expected_gen: u64,
) {
    row.set_subtitle(&format!("{} · {}", type_label, gettext("Checking…")));
    if let Some(btn) = button {
        btn.set_sensitive(false);
    }

    let generation_cell = generation_cell.clone();
    let button_weak = button.map(|b| b.downgrade());
    utils::spawn(glib::clone!(
        #[weak]
        row,
        async move {
            let res = model::SettingsDomain::new(client_id)
                .ping_proxy(Some(proxy))
                .await;
            if let Some(btn) = button_weak.and_then(|w| w.upgrade()) {
                btn.set_sensitive(true);
            }
            if generation_cell.get() != expected_gen {
                return;
            }

            let status = match res {
                Ok(s) if s.seconds >= 0.0 => {
                    let ms = (s.seconds * 1000.0).round().max(1.0) as i64;
                    crate::gettext_fmt!("{} ms", ms)
                }
                Ok(_) | Err(_) => gettext("Unavailable"),
            };
            row.set_subtitle(&format!("{type_label} · {status}"));
        }
    ));
}

fn confirm_remove_proxy(view: &ProxySettingsView, added: &tdlib::types::AddedProxy) {
    let Some(dialog_for_present) = view.dialog.upgrade() else {
        return;
    };

    let alert = adw::AlertDialog::builder()
        .heading(gettext("Delete Proxy?"))
        .body(crate::gettext_fmt!(
            "Remove {}:{} from saved proxies?",
            added.proxy.server,
            added.proxy.port
        ))
        .build();
    alert.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("delete", &gettext("Delete")),
    ]);
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    let proxy_id = added.id;
    let view = view.clone();
    alert.connect_response(Some("delete"), move |_, _| {
        let Some(dialog) = view.dialog.upgrade() else {
            return;
        };
        let Some(client_id) = dialog.client_id() else {
            return;
        };
        let view = view.clone();
        utils::spawn(async move {
            match model::SettingsDomain::new(client_id)
                .remove_proxy(proxy_id)
                .await
            {
                Ok(()) => {
                    if let Some(dialog) = view.dialog.upgrade() {
                        dialog.show_toast(&gettext("Proxy removed"));
                    }
                    refresh_proxy_settings(&view);
                }
                Err(err) => {
                    if let Some(dialog) = view.dialog.upgrade() {
                        dialog.show_error_toast(&gettext("Failed to remove proxy"), &err);
                    }
                }
            }
        });
    });

    alert.present(Some(&dialog_for_present));
}

fn open_proxy_form_subpage(
    dialog: &PreferencesDialog,
    editing: Option<tdlib::types::AddedProxy>,
    on_saved: Rc<dyn Fn()>,
) {
    let is_editing = editing.is_some();
    let title = if is_editing {
        gettext("Edit Proxy")
    } else {
        gettext("Add Proxy")
    };

    let page = adw::PreferencesPage::builder().title(&title).build();

    let server_group = adw::PreferencesGroup::builder()
        .title(gettext("Server Details"))
        .build();

    let type_model =
        gtk::StringList::new(&[&gettext("SOCKS5"), &gettext("HTTP"), &gettext("MTProto")]);
    let type_row = adw::ComboRow::builder()
        .title(gettext("Proxy Type"))
        .model(&type_model)
        .build();

    let server_row = adw::EntryRow::builder().title(gettext("Server")).build();

    let initial_port = editing
        .as_ref()
        .map(|a| f64::from(a.proxy.port.clamp(1, 65535)))
        .unwrap_or(DEFAULT_SOCKS5_PORT);
    let port_adjustment = gtk::Adjustment::new(initial_port, 1.0, 65535.0, 1.0, 100.0, 0.0);
    let port_row = adw::SpinRow::builder()
        .title(gettext("Port"))
        .adjustment(&port_adjustment)
        .digits(0)
        .numeric(true)
        .build();

    server_group.add(&type_row);
    server_group.add(&server_row);
    server_group.add(&port_row);

    let credentials_group = adw::PreferencesGroup::builder()
        .title(gettext("Credentials"))
        .build();

    let username_row = adw::EntryRow::builder()
        .title(gettext("Username (Optional)"))
        .build();
    let password_row = adw::PasswordEntryRow::builder()
        .title(gettext("Password (Optional)"))
        .build();
    let http_only_row = adw::SwitchRow::builder()
        .title(gettext("HTTP Only"))
        .subtitle(gettext(
            "Enable if the proxy does not support TCP tunneling via CONNECT",
        ))
        .build();
    let secret_row = adw::EntryRow::builder().title(gettext("Secret")).build();

    credentials_group.add(&username_row);
    credentials_group.add(&password_row);
    credentials_group.add(&http_only_row);
    credentials_group.add(&secret_row);

    if let Some(ref added) = editing {
        server_row.set_text(&added.proxy.server);
        type_row.set_selected(proxy_type_index(&added.proxy.r#type));
        match &added.proxy.r#type {
            tdlib::enums::ProxyType::Socks5(s) => {
                username_row.set_text(&s.username);
                password_row.set_text(&s.password);
            }
            tdlib::enums::ProxyType::Http(h) => {
                username_row.set_text(&h.username);
                password_row.set_text(&h.password);
                http_only_row.set_active(h.http_only);
            }
            tdlib::enums::ProxyType::Mtproto(m) => {
                secret_row.set_text(&m.secret);
            }
        }
    }

    let update_visible_fields = {
        let username_row = username_row.clone();
        let password_row = password_row.clone();
        let http_only_row = http_only_row.clone();
        let secret_row = secret_row.clone();
        move |selected: u32| {
            let is_socks5 = selected == 0;
            let is_http = selected == 1;
            let is_mtproto = selected == 2;
            username_row.set_visible(is_socks5 || is_http);
            password_row.set_visible(is_socks5 || is_http);
            http_only_row.set_visible(is_http);
            secret_row.set_visible(is_mtproto);
        }
    };
    update_visible_fields(type_row.selected());

    let port_customized = Rc::new(Cell::new(is_editing));
    let updating_port = Rc::new(Cell::new(false));

    port_row.connect_value_notify(glib::clone!(
        #[strong]
        port_customized,
        #[strong]
        updating_port,
        move |_| {
            if !updating_port.get() {
                port_customized.set(true);
            }
        }
    ));

    type_row.connect_selected_notify(glib::clone!(
        #[weak]
        port_row,
        #[strong]
        port_customized,
        #[strong]
        updating_port,
        move |combo| {
            let selected = combo.selected();
            update_visible_fields(selected);
            if !port_customized.get() {
                updating_port.set(true);
                port_row.set_value(default_port_for_type(selected));
                updating_port.set(false);
            }
        }
    ));

    let test_group = adw::PreferencesGroup::builder()
        .title(gettext("Connection Test"))
        .build();

    let test_status_row = adw::ActionRow::builder()
        .title(gettext("Status"))
        .subtitle(gettext("Not tested"))
        .use_markup(false)
        .build();

    let test_button_row = adw::ButtonRow::builder()
        .title(gettext("Test Connection"))
        .start_icon_name("network-transmit-receive-symbolic")
        .build();

    test_group.add(&test_status_row);
    test_group.add(&test_button_row);

    let actions_group = adw::PreferencesGroup::new();
    let save_enable_row = adw::ButtonRow::builder()
        .title(glib::markup_escape_text(&gettext("Save & Enable")))
        .build();
    save_enable_row.add_css_class("suggested-action");
    actions_group.add(&save_enable_row);

    let save_only_row = if editing.as_ref().is_some_and(|a| !a.is_enabled) {
        let row = adw::ButtonRow::builder().title(gettext("Save")).build();
        actions_group.add(&row);
        Some(row)
    } else {
        None
    };

    page.add(&server_group);
    page.add(&credentials_group);
    page.add(&test_group);
    page.add(&actions_group);

    let read_proxy = {
        let dialog = dialog.downgrade();
        let type_row = type_row.downgrade();
        let server_row = server_row.downgrade();
        let port_row = port_row.downgrade();
        let username_row = username_row.downgrade();
        let password_row = password_row.downgrade();
        let http_only_row = http_only_row.downgrade();
        let secret_row = secret_row.downgrade();
        move || -> Option<tdlib::types::Proxy> {
            let dialog = dialog.upgrade()?;
            let type_row = type_row.upgrade()?;
            let server_row = server_row.upgrade()?;
            let port_row = port_row.upgrade()?;
            let username_row = username_row.upgrade()?;
            let password_row = password_row.upgrade()?;
            let http_only_row = http_only_row.upgrade()?;
            let secret_row = secret_row.upgrade()?;
            build_proxy_from_form(
                &dialog,
                type_row.selected(),
                &server_row,
                &port_row,
                &username_row,
                &password_row,
                &http_only_row,
                &secret_row,
            )
        }
    };

    test_button_row.connect_activated(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        test_status_row,
        #[weak]
        test_button_row,
        #[strong]
        read_proxy,
        move |_| {
            let Some(proxy) = read_proxy() else {
                test_status_row.set_subtitle(&gettext("Invalid proxy configuration"));
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                dialog.show_toast(&gettext("Session is not active"));
                return;
            };

            test_button_row.set_sensitive(false);
            test_status_row.set_subtitle(&gettext("Testing connection…"));

            utils::spawn(glib::clone!(
                #[weak]
                dialog,
                #[weak]
                test_status_row,
                #[weak]
                test_button_row,
                async move {
                    let settings_domain = model::SettingsDomain::new(client_id);
                    match settings_domain
                        .test_proxy(proxy.clone(), 0, TEST_TIMEOUT_SECONDS)
                        .await
                    {
                        Ok(()) => {
                            let msg = match settings_domain.ping_proxy(Some(proxy)).await {
                                Ok(s) if s.seconds >= 0.0 => {
                                    let ms = (s.seconds * 1000.0).round().max(1.0) as i64;
                                    crate::gettext_fmt!("Connected · {} ms", ms)
                                }
                                Ok(_) | Err(_) => gettext("Connected"),
                            };
                            test_status_row.set_subtitle(&msg);
                            dialog.show_toast(&msg);
                        }
                        Err(err) => {
                            let err_text = if err.message.is_empty() {
                                crate::gettext_fmt!("Failed (error {})", err.code)
                            } else {
                                crate::gettext_fmt!("Failed: {}", err.message)
                            };
                            test_status_row.set_subtitle(&err_text);
                            dialog.show_error_toast(&gettext("Proxy test failed"), &err);
                        }
                    }
                    test_button_row.set_sensitive(true);
                }
            ));
        }
    ));

    let wire_save = |btn: &adw::ButtonRow, enable: bool| {
        let edit_id = editing.as_ref().map(|a| a.id);
        let read_proxy = read_proxy.clone();
        let on_saved = on_saved.clone();
        let save_enable_weak = save_enable_row.downgrade();
        let save_only_weak = save_only_row.as_ref().map(|r| r.downgrade());

        btn.connect_activated(glib::clone!(
            #[weak]
            dialog,
            move |_| {
                let Some(proxy) = read_proxy() else {
                    return;
                };
                let Some(client_id) = dialog.client_id() else {
                    dialog.show_toast(&gettext("Session is not active"));
                    return;
                };

                if let Some(r) = save_enable_weak.upgrade() {
                    r.set_sensitive(false);
                }
                if let Some(r) = save_only_weak.as_ref().and_then(|w| w.upgrade()) {
                    r.set_sensitive(false);
                }

                let on_saved = on_saved.clone();
                let save_enable_weak = save_enable_weak.clone();
                let save_only_weak = save_only_weak.clone();
                utils::spawn(glib::clone!(
                    #[weak]
                    dialog,
                    async move {
                        let settings_domain = model::SettingsDomain::new(client_id);
                        let res = match edit_id {
                            Some(proxy_id) => {
                                settings_domain.edit_proxy(proxy_id, proxy, enable).await
                            }
                            None => settings_domain.add_proxy(proxy, enable).await,
                        };

                        match res {
                            Ok(_) => {
                                let toast_msg = match (edit_id.is_some(), enable) {
                                    (true, true) => gettext("Proxy updated and enabled"),
                                    (true, false) => gettext("Proxy updated"),
                                    (false, true) => gettext("Proxy added and enabled"),
                                    (false, false) => gettext("Proxy added"),
                                };
                                dialog.show_toast(&toast_msg);
                                dialog.pop_subpage();
                                on_saved();
                            }
                            Err(err) => {
                                if let Some(r) = save_enable_weak.upgrade() {
                                    r.set_sensitive(true);
                                }
                                if let Some(r) = save_only_weak.as_ref().and_then(|w| w.upgrade()) {
                                    r.set_sensitive(true);
                                }
                                let ctx = if edit_id.is_some() {
                                    gettext("Failed to update proxy")
                                } else {
                                    gettext("Failed to add proxy")
                                };
                                dialog.show_error_toast(&ctx, &err);
                            }
                        }
                    }
                ));
            }
        ));
    };

    wire_save(&save_enable_row, true);
    if let Some(ref save_only_row) = save_only_row {
        wire_save(save_only_row, false);
    }

    dialog.push_preferences_subpage(&title, &page);
}

#[allow(clippy::too_many_arguments)]
fn build_proxy_from_form(
    dialog: &PreferencesDialog,
    selected_type: u32,
    server_row: &adw::EntryRow,
    port_row: &adw::SpinRow,
    username_row: &adw::EntryRow,
    password_row: &adw::PasswordEntryRow,
    http_only_row: &adw::SwitchRow,
    secret_row: &adw::EntryRow,
) -> Option<tdlib::types::Proxy> {
    let server = server_row.text().trim().to_string();
    if server.is_empty() {
        dialog.show_toast(&gettext("Server address is required"));
        server_row.grab_focus();
        return None;
    }

    let port = (port_row.value().round() as i32).clamp(1, 65535);

    let proxy_type = match selected_type {
        0 => tdlib::enums::ProxyType::Socks5(tdlib::types::ProxyTypeSocks5 {
            username: username_row.text().trim().to_string(),
            password: password_row.text().to_string(),
        }),
        1 => tdlib::enums::ProxyType::Http(tdlib::types::ProxyTypeHttp {
            username: username_row.text().trim().to_string(),
            password: password_row.text().to_string(),
            http_only: http_only_row.is_active(),
        }),
        _ => {
            let secret = secret_row.text().trim().to_string();
            if secret.is_empty() {
                dialog.show_toast(&gettext("Secret is required for MTProto proxy"));
                secret_row.grab_focus();
                return None;
            }
            tdlib::enums::ProxyType::Mtproto(tdlib::types::ProxyTypeMtproto { secret })
        }
    };

    Some(tdlib::types::Proxy {
        server,
        port,
        r#type: proxy_type,
    })
}
