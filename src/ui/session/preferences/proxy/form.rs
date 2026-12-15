use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::super::PreferencesDialog;
use crate::model;
use crate::utils;

const DEFAULT_SOCKS5_PORT: f64 = 1080.0;
const DEFAULT_HTTP_PORT: f64 = 8080.0;
const DEFAULT_MTPROTO_PORT: f64 = 443.0;
const TEST_TIMEOUT_SECONDS: f64 = 10.0;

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

pub(super) fn open_proxy_form_subpage(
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
