mod profile;
mod subpages;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::glib::clone;

use super::{form_kit, PreferencesDialog};
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("account")
        .title(gettext("Account"))
        .icon_name("avatar-default-symbolic")
        .build();

    let session_model = dialog.session_model();
    let me = session_model.as_ref().and_then(|s| s.me());
    let client_id = dialog.client_id();

    let (header_group, premium_badge) = build_profile_header_group(dialog, me.as_ref());
    page.add(&header_group);

    let info_state = profile::build_profile_info_group(dialog, session_model.as_ref(), me.as_ref());
    page.add(&info_state.group);

    page.add(&build_account_actions_group(dialog));

    if let (Some(me), Some(client_id)) = (me, client_id) {
        profile::load_account_details(
            dialog,
            session_model,
            me,
            client_id,
            &premium_badge,
            info_state,
        );
    }

    page
}

fn build_profile_header_group(
    dialog: &PreferencesDialog,
    me: Option<&model::User>,
) -> (adw::PreferencesGroup, gtk::Box) {
    let group = adw::PreferencesGroup::new();

    let card_row = adw::PreferencesRow::builder()
        .activatable(false)
        .selectable(false)
        .build();

    let root_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(16)
        .margin_end(16)
        .halign(gtk::Align::Center)
        .build();

    let avatar = ui::Avatar::new();
    avatar.set_size(72);
    avatar.set_halign(gtk::Align::Center);
    avatar.set_item(me.map(|u| u.upcast_ref::<glib::Object>().clone()));
    root_box.append(&avatar);

    let info_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .halign(gtk::Align::Center)
        .build();

    let name_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();

    let name_label = gtk::Label::builder()
        .css_classes(["title-2"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    name_row.append(&name_label);

    let premium_badge = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .visible(false)
        .tooltip_text(gettext("Telegram Premium"))
        .build();
    let premium_icon = gtk::Image::from_icon_name("starred-symbolic");
    premium_icon.add_css_class("accent");
    let premium_label = gtk::Label::builder()
        .label(gettext("Premium"))
        .css_classes(["caption", "accent"])
        .build();
    premium_badge.append(&premium_icon);
    premium_badge.append(&premium_label);
    name_row.append(&premium_badge);

    info_box.append(&name_row);

    let username_label = gtk::Label::builder()
        .css_classes(["dim-label"])
        .selectable(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    info_box.append(&username_label);

    let phone_label = gtk::Label::builder()
        .css_classes(["dim-label", "caption"])
        .selectable(true)
        .build();
    info_box.append(&phone_label);

    root_box.append(&info_box);

    let button_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .margin_top(4)
        .build();

    let change_photo_btn = gtk::Button::builder()
        .label(gettext("Change Profile Photo"))
        .css_classes(["pill"])
        .build();
    let delete_photo_btn = gtk::Button::builder()
        .label(gettext("Delete Profile Photo"))
        .css_classes(["pill", "destructive-action"])
        .build();

    button_box.append(&change_photo_btn);
    button_box.append(&delete_photo_btn);
    root_box.append(&button_box);

    card_row.set_child(Some(&root_box));
    group.add(&card_row);

    let update_header = clone!(
        #[weak]
        name_label,
        #[weak]
        username_label,
        #[weak]
        phone_label,
        #[weak]
        delete_photo_btn,
        move |user: Option<&model::User>| {
            if let Some(user) = user {
                name_label.set_text(&strings::user_display_name(user, true));

                let username = user.username();
                if username.is_empty() {
                    username_label.set_visible(false);
                } else {
                    username_label.set_text(&format!("@{username}"));
                    username_label.set_visible(true);
                }

                let phone = user.phone_number();
                if phone.is_empty() {
                    phone_label.set_visible(false);
                } else {
                    let formatted = if phone.starts_with('+') {
                        phone
                    } else {
                        format!("+{phone}")
                    };
                    phone_label.set_text(&formatted);
                    phone_label.set_visible(true);
                }

                delete_photo_btn.set_sensitive(user.avatar().is_some());
            } else {
                name_label.set_text(&gettext("Unknown"));
                username_label.set_visible(false);
                phone_label.set_visible(false);
                delete_photo_btn.set_sensitive(false);
            }
        }
    );

    update_header(me);

    if let Some(me) = me {
        let handler_id = Rc::new(RefCell::new(Some(me.connect_notify_local(
            None,
            move |user, pspec| {
                if matches!(
                    pspec.name(),
                    "first-name" | "last-name" | "username" | "phone-number" | "avatar"
                ) {
                    update_header(Some(user));
                }
            },
        ))));
        group.connect_destroy(clone!(
            #[weak]
            me,
            move |_| {
                if let Some(id) = handler_id.borrow_mut().take() {
                    me.disconnect(id);
                }
            }
        ));
    }

    change_photo_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_change_profile_photo(&dialog).await;
                }
            ));
        }
    ));

    delete_photo_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_delete_profile_photo(&dialog).await;
                }
            ));
        }
    ));

    (group, premium_badge)
}

async fn on_change_profile_photo(dialog: &PreferencesDialog) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let file_dialog = gtk::FileDialog::builder()
        .title(gettext("Select Profile Photo"))
        .modal(true)
        .build();

    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Images")));
    filter.add_mime_type("image/*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    file_dialog.set_filters(Some(&filters));
    file_dialog.set_default_filter(Some(&filter));

    let parent = dialog.root().and_downcast::<gtk::Window>();
    let Ok(file) = file_dialog.open_future(parent.as_ref()).await else {
        return;
    };

    let Some(path) = file.path().and_then(|p| p.to_str().map(str::to_owned)) else {
        dialog.show_toast(&gettext("Could not access the selected file"));
        return;
    };

    let photo = tdlib::enums::InputChatPhoto::Static(tdlib::types::InputChatPhotoStatic {
        photo: tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal { path }),
    });

    let settings_domain = model::SettingsDomain::new(client_id);
    match settings_domain.set_profile_photo(photo, true).await {
        Ok(()) => dialog.show_toast(&gettext("Profile photo updated")),
        Err(err) => dialog.show_error_toast(&gettext("Failed to update profile photo"), &err),
    }
}

async fn on_delete_profile_photo(dialog: &PreferencesDialog) {
    let Some(client_id) = dialog.client_id() else {
        return;
    };
    let Some(me) = dialog.session_model().and_then(|s| s.me()) else {
        return;
    };

    let settings_domain = model::SettingsDomain::new(client_id);
    let photos = match settings_domain.get_user_profile_photos(me.id(), 0, 1).await {
        Ok(photos) => photos,
        Err(err) => {
            dialog.show_error_toast(&gettext("Failed to load profile photos"), &err);
            return;
        }
    };

    let Some(photo) = photos.photos.first() else {
        dialog.show_toast(&gettext("No profile photo to delete"));
        return;
    };
    let photo_id = photo.id;

    let confirmed = form_kit::confirm_destructive(
        dialog,
        &gettext("Delete Profile Photo?"),
        &gettext("Your current profile photo will be permanently deleted."),
        &gettext("_Delete"),
    )
    .await;
    if !confirmed {
        return;
    }

    match settings_domain.delete_profile_photo(photo_id).await {
        Ok(()) => dialog.show_toast(&gettext("Profile photo deleted")),
        Err(err) => dialog.show_error_toast(&gettext("Failed to delete profile photo"), &err),
    }
}

fn build_account_actions_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Account Actions"))
        .build();

    let add_account_row = adw::ActionRow::builder()
        .title(gettext("Add Another Account"))
        .subtitle(gettext("Log in to an additional Telegram account"))
        .activatable(true)
        .build();
    add_account_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    add_account_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    add_account_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            if let Some(app) = gio::Application::default() {
                app.activate_action("new-login-production-server", None);
            }
            dialog.close();
        }
    ));

    group.add(&add_account_row);

    let log_out_row = adw::ButtonRow::builder()
        .title(gettext("Log Out"))
        .css_classes(["destructive-action"])
        .build();

    log_out_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            utils::spawn(clone!(
                #[weak]
                dialog,
                async move {
                    on_log_out(&dialog).await;
                }
            ));
        }
    ));

    group.add(&log_out_row);

    group
}

async fn on_log_out(dialog: &PreferencesDialog) {
    let confirmed = form_kit::confirm_destructive(
        dialog,
        &gettext("Log Out?"),
        &gettext(
            "Are you sure you want to log out of this account? Local session data will be removed.",
        ),
        &gettext("_Log Out"),
    )
    .await;
    if !confirmed {
        return;
    }

    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let client = dialog.session_model().and_then(|m| m.client());
    match model::SettingsDomain::new(client_id).log_out().await {
        Ok(()) => {
            if let Some(client) = client {
                client.remove();
            }
            dialog.close();
        }
        Err(err) => dialog.show_error_toast(&gettext("Failed to log out"), &err),
    }
}
