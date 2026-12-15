mod form;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::model;
use crate::utils;

use super::form_kit::{self, ManagedGroupRows};
use super::PreferencesDialog;

#[derive(Clone)]
struct ProxySettingsView {
    dialog: glib::WeakRef<PreferencesDialog>,
    summary_row: glib::WeakRef<adw::ActionRow>,
    use_proxy_switch: glib::WeakRef<adw::SwitchRow>,
    saved_group: glib::WeakRef<adw::PreferencesGroup>,
    saved_rows: ManagedGroupRows,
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
        saved_rows: ManagedGroupRows::new(),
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
            form::open_proxy_form_subpage(&dialog, None, on_changed.clone());
        }
    ));

    dialog.push_preferences_subpage(&gettext("Proxy Settings"), &page);
    refresh_proxy_settings(&view);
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

                let Some(saved_group) = view.saved_group.upgrade() else {
                    return;
                };
                view.saved_rows.clear(&saved_group);

                if proxies.is_empty() {
                    view.saved_rows.add_status_row(
                        &saved_group,
                        &gettext("No Saved Proxies"),
                        Some(&gettext(
                            "Add a SOCKS5, HTTP, or MTProto proxy server to get started.",
                        )),
                    );
                } else {
                    for added_proxy in proxies {
                        let row = build_saved_proxy_row(&view, added_proxy, client_id, gen);
                        view.saved_rows.add(&saved_group, &row);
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
        form::open_proxy_form_subpage(&dialog, Some(added_for_edit.clone()), on_saved);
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
    let Some(dialog) = view.dialog.upgrade() else {
        return;
    };

    let proxy_id = added.id;
    let body = crate::gettext_fmt!(
        "Remove {}:{} from saved proxies?",
        added.proxy.server,
        added.proxy.port
    );
    let view = view.clone();
    utils::spawn(async move {
        let confirmed = form_kit::confirm_destructive(
            &dialog,
            &gettext("Delete Proxy?"),
            &body,
            &gettext("Delete"),
        )
        .await;
        if !confirmed {
            return;
        }
        let Some(client_id) = dialog.client_id() else {
            return;
        };
        match model::SettingsDomain::new(client_id)
            .remove_proxy(proxy_id)
            .await
        {
            Ok(()) => {
                dialog.show_toast(&gettext("Proxy removed"));
                refresh_proxy_settings(&view);
            }
            Err(err) => {
                dialog.show_error_toast(&gettext("Failed to remove proxy"), &err);
            }
        }
    });
}
