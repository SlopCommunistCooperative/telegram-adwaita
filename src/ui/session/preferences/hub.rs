//! Telegram macOS / Web-inspired Settings Hub with centered Profile Hero,
//! Contact & QR card, and macOS-style colored squircle icon badges.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use crate::model;
use crate::ui;

use super::PreferencesDialog;

struct CategoryRowSpec {
    page_name: &'static str,
    title: String,
    subtitle: String,
    icon_name: &'static str,
    badge_class: &'static str,
    keywords: &'static str,
}

/// Builds the root Settings Hub `adw::NavigationPage`.
pub(super) fn build_hub_page(dialog: &PreferencesDialog) -> adw::NavigationPage {
    let header_bar = adw::HeaderBar::new();

    let search_toggle = gtk::ToggleButton::builder()
        .icon_name("system-search-symbolic")
        .tooltip_text(gettext("Search Settings"))
        .focus_on_click(false)
        .build();
    let edit_btn = gtk::Button::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text(gettext("Edit Profile"))
        .focus_on_click(false)
        .build();
    edit_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| dialog.open_section("account")
    ));
    header_bar.pack_end(&edit_btn);
    header_bar.pack_end(&search_toggle);

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search settings…"))
        .hexpand(true)
        .build();
    let search_bar = gtk::SearchBar::builder()
        .child(&search_entry)
        .key_capture_widget(dialog)
        .build();
    search_bar
        .bind_property("search-mode-enabled", &search_toggle, "active")
        .bidirectional()
        .sync_create()
        .build();

    let page = adw::PreferencesPage::new();
    page.add_css_class("settings-hub-page");

    let hero_group = build_profile_hero_group(dialog);
    let contact_group = build_contact_info_group(dialog);
    let (categories_group, searchable_rows) = build_categories_group(dialog);
    let actions_group = build_quick_actions_group(dialog);

    page.add(&hero_group);
    page.add(&contact_group);
    page.add(&categories_group);
    page.add(&actions_group);

    search_entry.connect_search_changed(clone!(
        #[weak]
        hero_group,
        #[weak]
        contact_group,
        #[weak]
        actions_group,
        move |entry| {
            let query = entry.text().trim().to_lowercase();
            let searching = !query.is_empty();
            hero_group.set_visible(!searching);
            contact_group.set_visible(!searching);
            actions_group.set_visible(!searching);
            for (row, haystack) in &searchable_rows {
                row.set_visible(!searching || haystack.contains(&query));
            }
        }
    ));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header_bar);
    toolbar.add_top_bar(&search_bar);
    toolbar.set_content(Some(&page));

    adw::NavigationPage::builder()
        .tag("hub")
        .title(gettext("Settings"))
        .child(&toolbar)
        .build()
}

pub(super) fn make_macos_icon_badge(icon_name: &str, badge_class: &str) -> adw::Bin {
    let image = gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(16)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();

    adw::Bin::builder()
        .child(&image)
        .valign(gtk::Align::Center)
        .css_classes(["settings-icon-badge", badge_class])
        .build()
}

fn build_profile_hero_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();

    let hero_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(8)
        .build();

    let me = dialog.session_model().and_then(|m| m.me());

    let avatar = ui::Avatar::new();
    avatar.set_size(84);
    avatar.set_halign(gtk::Align::Center);
    if let Some(ref user) = me {
        avatar.set_item(Some(user.clone().upcast()));
    }

    let name_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .margin_top(4)
        .build();

    let name_label = gtk::Label::builder()
        .css_classes(["title-1"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let premium_badge = gtk::Image::builder()
        .icon_name("tg-star-filled-symbolic")
        .pixel_size(16)
        .tooltip_text(gettext("Telegram Premium"))
        .css_classes(["accent"])
        .visible(me.as_ref().is_some_and(|u| u.is_premium()))
        .build();

    let status_label = gtk::Label::builder()
        .label(gettext("online"))
        .css_classes(["caption", "accent"])
        .build();

    if let Some(ref user) = me {
        update_hero_name(&name_label, user);
        let h1 = user.connect_first_name_notify(clone!(
            #[weak]
            name_label,
            move |u| update_hero_name(&name_label, u)
        ));
        let h2 = user.connect_last_name_notify(clone!(
            #[weak]
            name_label,
            move |u| update_hero_name(&name_label, u)
        ));
        let h3 = user.connect_is_premium_notify(clone!(
            #[weak]
            premium_badge,
            move |u| premium_badge.set_visible(u.is_premium())
        ));
        let user_weak = user.downgrade();
        let handlers = std::cell::RefCell::new(vec![h1, h2, h3]);
        hero_box.connect_destroy(move |_| {
            if let Some(u) = user_weak.upgrade() {
                for id in handlers.borrow_mut().drain(..) {
                    u.disconnect(id);
                }
            }
        });
    }

    name_row.append(&name_label);
    name_row.append(&premium_badge);
    hero_box.append(&avatar);
    hero_box.append(&name_row);
    hero_box.append(&status_label);

    // Click avatar/name hero to edit profile
    let click = gtk::GestureClick::new();
    click.connect_released(clone!(
        #[weak]
        dialog,
        move |_, _, _, _| dialog.open_section("account")
    ));
    hero_box.add_controller(click);

    group.add(&hero_box);
    group
}

fn update_hero_name(label: &gtk::Label, user: &model::User) {
    let first = user.first_name();
    let last = user.last_name();
    let full = if last.is_empty() {
        first
    } else {
        format!("{first} {last}")
    };
    label.set_label(&full);
}

fn build_contact_info_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let me = dialog.session_model().and_then(|m| m.me());

    let phone = me
        .as_ref()
        .map(|u| format_phone_display(&u.phone_number()))
        .unwrap_or_default();
    let username = me.as_ref().map(|u| u.username()).unwrap_or_default();

    if !phone.is_empty() {
        let phone_row = adw::ActionRow::builder()
            .title(&phone)
            .subtitle(gettext("Phone"))
            .activatable(true)
            .use_markup(false)
            .build();
        phone_row.add_prefix(&make_macos_icon_badge("tg-phone-symbolic", "badge-green"));
        let phone_copy = phone.clone();
        phone_row.connect_activated(clone!(
            #[weak]
            dialog,
            move |row| {
                row.clipboard().set_text(&phone_copy);
                dialog.show_toast(&gettext("Phone number copied"));
            }
        ));
        group.add(&phone_row);
    }

    let username_title = if username.is_empty() {
        gettext("Set Username")
    } else {
        format!("@{username}")
    };
    let username_row = adw::ActionRow::builder()
        .title(&username_title)
        .subtitle(gettext("Username"))
        .activatable(true)
        .use_markup(false)
        .build();
    username_row.add_prefix(&make_macos_icon_badge("tg-at-symbolic", "badge-blue"));

    let qr_btn = gtk::Button::builder()
        .icon_name("tg-qrcode-symbolic")
        .tooltip_text(gettext("Show My QR Code"))
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .css_classes(["flat", "circular"])
        .build();
    let qr_username = username.clone();
    let qr_user_id = me.as_ref().map(|u| u.id()).unwrap_or(0);
    qr_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            push_profile_qr_subpage(&dialog, &qr_username, qr_user_id);
        }
    ));
    username_row.add_suffix(&qr_btn);

    let username_copy = username.clone();
    username_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |row| {
            if username_copy.is_empty() {
                dialog.open_section("account");
            } else {
                row.clipboard().set_text(&format!("@{username_copy}"));
                dialog.show_toast(&gettext("Username copied"));
            }
        }
    ));
    group.add(&username_row);

    group
}

fn build_categories_group(
    dialog: &PreferencesDialog,
) -> (adw::PreferencesGroup, Vec<(adw::ActionRow, String)>) {
    let group = adw::PreferencesGroup::new();

    let specs = vec![
        CategoryRowSpec {
            page_name: "account",
            title: gettext("Account"),
            subtitle: gettext("Profile Photo, Username, Bio, Birthday"),
            icon_name: "tg-user-filled-symbolic",
            badge_class: "badge-blue",
            keywords: "account profile name bio username birthday photo channel logout",
        },
        CategoryRowSpec {
            page_name: "appearance",
            title: gettext("General Settings"),
            subtitle: gettext("Wallpaper, Theme, Text Size, Language"),
            icon_name: "tg-palette-filled-symbolic",
            badge_class: "badge-orange",
            keywords: "general appearance theme dark light wallpaper background font scale language translate ctrl enter animations autoplay",
        },
        CategoryRowSpec {
            page_name: "notifications",
            title: gettext("Notifications"),
            subtitle: gettext("Desktop Alerts, Previews, Badges, Exceptions"),
            icon_name: "tg-bell-filled-symbolic",
            badge_class: "badge-red",
            keywords: "notifications sounds alerts preview badges muted exceptions",
        },
        CategoryRowSpec {
            page_name: "privacy",
            title: gettext("Privacy and Security"),
            subtitle: gettext("Last Seen, Two-Step Verification, Blocked Users"),
            icon_name: "tg-privacy-symbolic",
            badge_class: "badge-slate",
            keywords: "privacy security password 2fa blocked last seen phone auto delete ttl",
        },
        CategoryRowSpec {
            page_name: "devices",
            title: gettext("Devices"),
            subtitle: gettext("Active Sessions & Linked Devices"),
            icon_name: "tg-devices-symbolic",
            badge_class: "badge-teal",
            keywords: "devices sessions active terminate security",
        },
        CategoryRowSpec {
            page_name: "data",
            title: gettext("Data and Storage"),
            subtitle: gettext("Media Auto-Download, Cache, Message Archive"),
            icon_name: "tg-storage-symbolic",
            badge_class: "badge-green",
            keywords: "data storage cache media auto download archive deleted messages",
        },
        CategoryRowSpec {
            page_name: "folders",
            title: gettext("Chat Folders"),
            subtitle: gettext("Sort chats into folders and tabs"),
            icon_name: "tg-folder-filled-symbolic",
            badge_class: "badge-sky",
            keywords: "folders chat tabs groups channels bots invite links",
        },
        CategoryRowSpec {
            page_name: "proxy",
            title: gettext("Network and Proxy"),
            subtitle: gettext("SOCKS5, HTTP, MTProto Connection Settings"),
            icon_name: "tg-proxy-symbolic",
            badge_class: "badge-purple",
            keywords: "proxy network socks5 http mtproto connection ping",
        },
    ];

    let mut searchable = Vec::with_capacity(specs.len());
    for spec in specs {
        let row = adw::ActionRow::builder()
            .title(&spec.title)
            .subtitle(&spec.subtitle)
            .activatable(true)
            .use_markup(false)
            .build();
        row.add_prefix(&make_macos_icon_badge(spec.icon_name, spec.badge_class));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

        let page_name = spec.page_name;
        row.connect_activated(clone!(
            #[weak]
            dialog,
            move |_| dialog.open_section(page_name)
        ));

        let haystack = format!(
            "{} {} {}",
            spec.title.to_lowercase(),
            spec.subtitle.to_lowercase(),
            spec.keywords
        );
        searchable.push((row.clone(), haystack));
        group.add(&row);
    }

    (group, searchable)
}

fn build_quick_actions_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();

    let saved_row = adw::ActionRow::builder()
        .title(gettext("Saved Messages"))
        .subtitle(gettext("Cloud storage for your notes and media"))
        .activatable(true)
        .use_markup(false)
        .build();
    saved_row.add_prefix(&make_macos_icon_badge(
        "tg-bookmark-filled-symbolic",
        "badge-sky",
    ));
    saved_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    saved_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.session().open_saved_messages();
            dialog.close();
        }
    ));
    group.add(&saved_row);

    let add_account_row = adw::ActionRow::builder()
        .title(gettext("Add Another Account"))
        .subtitle(gettext("Sign in with an additional Telegram account"))
        .activatable(true)
        .use_markup(false)
        .build();
    add_account_row.add_prefix(&make_macos_icon_badge("list-add-symbolic", "badge-green"));
    add_account_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    add_account_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            let _ = dialog
                .session()
                .activate_action("app.new-login-production-server", None);
            dialog.close();
        }
    ));
    group.add(&add_account_row);

    group
}

fn push_profile_qr_subpage(dialog: &PreferencesDialog, username: &str, user_id: i64) {
    let link = if !username.is_empty() {
        format!("https://t.me/{username}")
    } else if user_id != 0 {
        format!("tg://user?id={user_id}")
    } else {
        return;
    };

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();

    let qr_card = gtk::Box::builder()
        .halign(gtk::Align::Center)
        .css_classes(["card", "settings-qr-card"])
        .build();

    if let Some(texture) = render_qr_texture(&link, 220) {
        let pic = gtk::Picture::builder()
            .paintable(&texture)
            .width_request(220)
            .height_request(220)
            .can_shrink(false)
            .build();
        qr_card.append(&pic);
    }

    let handle_lbl = gtk::Label::builder()
        .label(if !username.is_empty() {
            format!("@{username}")
        } else {
            link.clone()
        })
        .css_classes(["title-2", "accent"])
        .build();

    let hint_lbl = gtk::Label::builder()
        .label(gettext("Scan this QR code to open your Telegram profile."))
        .css_classes(["dim-label"])
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();

    let copy_btn = gtk::Button::builder()
        .label(gettext("Copy Profile Link"))
        .halign(gtk::Align::Center)
        .focus_on_click(false)
        .css_classes(["pill", "suggested-action"])
        .build();
    let link_copy = link.clone();
    copy_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |btn| {
            btn.clipboard().set_text(&link_copy);
            dialog.show_toast(&gettext("Profile link copied"));
        }
    ));

    content.append(&qr_card);
    content.append(&handle_lbl);
    content.append(&hint_lbl);
    content.append(&copy_btn);

    dialog.push_widget_subpage(&gettext("QR Code"), &content);
}

fn render_qr_texture(text: &str, size: usize) -> Option<gdk::MemoryTexture> {
    let symbol = qrcode_generator::qr::Encoder::new(qrcode_generator::qr::ErrorCorrection::Low)
        .encode_text(text)
        .ok()?;
    let luma = qrcode_generator::Renderer::new(&symbol, size)
        .quiet_zone(2)
        .to_luma8()
        .ok()?;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for px in luma {
        rgba.extend_from_slice(&[px, px, px, 255]);
    }
    Some(gdk::MemoryTexture::new(
        size as i32,
        size as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(rgba),
        size * 4,
    ))
}

fn format_phone_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('+') {
        trimmed.to_string()
    } else {
        format!("+{trimmed}")
    }
}
