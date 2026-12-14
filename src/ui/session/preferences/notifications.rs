use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::PreferencesDialog;
use crate::utils;

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("notifications")
        .title(gettext("Notifications"))
        .icon_name("preferences-system-notifications-symbolic")
        .build();

    page.add(&build_desktop_group(dialog));

    let (scopes_group, scope_controls) = build_scopes_group(dialog);
    page.add(&scopes_group);

    page.add(&build_exceptions_group(dialog));
    page.add(&build_reset_group(dialog, scope_controls));

    page
}

fn build_desktop_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let settings = dialog.settings();

    let group = adw::PreferencesGroup::builder()
        .title(gettext("Desktop Notifications"))
        .build();

    let enabled_row = adw::SwitchRow::builder()
        .title(gettext("Show Desktop Notifications"))
        .subtitle(gettext(
            "Display system notifications for incoming messages and calls",
        ))
        .build();
    settings
        .bind("notifications-enabled", &enabled_row, "active")
        .flags(gio::SettingsBindFlags::DEFAULT)
        .build();

    let preview_row = adw::SwitchRow::builder()
        .title(gettext("Show Message Preview"))
        .subtitle(gettext(
            "Include sender and message text in desktop notifications",
        ))
        .build();
    settings
        .bind("notifications-show-preview", &preview_row, "active")
        .flags(gio::SettingsBindFlags::DEFAULT)
        .build();
    enabled_row
        .bind_property("active", &preview_row, "sensitive")
        .sync_create()
        .build();

    let unread_muted_row = adw::SwitchRow::builder()
        .title(gettext("Include Muted Chats in Unread Counter"))
        .subtitle(gettext(
            "Count unread messages from muted chats in badge totals",
        ))
        .build();
    settings
        .bind("unread-badge-include-muted", &unread_muted_row, "active")
        .flags(gio::SettingsBindFlags::DEFAULT)
        .build();

    group.add(&enabled_row);
    group.add(&preview_row);
    group.add(&unread_muted_row);

    group
}

fn build_scopes_group(dialog: &PreferencesDialog) -> (adw::PreferencesGroup, Vec<ScopeControls>) {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Telegram Notifications"))
        .description(gettext(
            "Synchronized notification settings for each chat type",
        ))
        .build();

    let (private_row, private_controls) = ScopeControls::new(
        dialog,
        tdlib::enums::NotificationSettingsScope::PrivateChats,
        gettext("Private Chats"),
        false,
    );
    let (group_row, group_controls) = ScopeControls::new(
        dialog,
        tdlib::enums::NotificationSettingsScope::GroupChats,
        gettext("Group Chats"),
        true,
    );
    let (channel_row, channel_controls) = ScopeControls::new(
        dialog,
        tdlib::enums::NotificationSettingsScope::ChannelChats,
        gettext("Channels"),
        true,
    );

    group.add(&private_row);
    group.add(&group_row);
    group.add(&channel_row);

    private_controls.load(dialog);
    group_controls.load(dialog);
    channel_controls.load(dialog);

    (
        group,
        vec![private_controls, group_controls, channel_controls],
    )
}

fn build_exceptions_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();

    let exceptions_row = adw::ActionRow::builder()
        .title(gettext("Chat Exceptions"))
        .subtitle(gettext("Manage chats with custom notification settings"))
        .activatable(true)
        .build();
    exceptions_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    exceptions_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            open_exceptions_subpage(&dialog);
        }
    ));

    group.add(&exceptions_row);
    group
}

fn build_reset_group(
    dialog: &PreferencesDialog,
    scope_controls: Vec<ScopeControls>,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();

    let reset_row = adw::ButtonRow::builder()
        .title(gettext("Reset All Notifications"))
        .css_classes(["destructive-action"])
        .build();

    reset_row.connect_activated(clone!(
        #[weak]
        dialog,
        move |_| {
            confirm_reset_all(&dialog, &scope_controls);
        }
    ));

    group.add(&reset_row);
    group
}

fn confirm_reset_all(dialog: &PreferencesDialog, scope_controls: &[ScopeControls]) {
    let alert = adw::AlertDialog::builder()
        .heading(gettext("Reset All Notifications?"))
        .body(gettext(
            "This will reset all Telegram notification settings, including all custom chat exceptions, back to their default values.",
        ))
        .build();

    alert.add_response("cancel", &gettext("Cancel"));
    alert.add_response("reset", &gettext("Reset"));
    alert.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    let controls = scope_controls.to_vec();
    alert.connect_response(
        Some("reset"),
        clone!(
            #[weak]
            dialog,
            move |_, _| {
                let Some(client_id) = dialog.client_id() else {
                    return;
                };
                let controls = controls.clone();
                utils::spawn(clone!(
                    #[weak]
                    dialog,
                    async move {
                        match tdlib::functions::reset_all_notification_settings(client_id).await {
                            Ok(()) => {
                                for scope in &controls {
                                    scope.load(&dialog);
                                }
                                dialog.show_toast(&gettext("All notification settings reset"));
                            }
                            Err(err) => {
                                dialog.show_error_toast(
                                    &gettext("Failed to reset notification settings"),
                                    &err,
                                );
                            }
                        }
                    }
                ));
            }
        ),
    );

    alert.present(Some(dialog));
}

fn open_exceptions_subpage(dialog: &PreferencesDialog) {
    let subpage = adw::PreferencesPage::builder()
        .title(gettext("Chat Exceptions"))
        .build();
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Custom Notification Settings"))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading exceptions…"))
        .activatable(false)
        .build();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .valign(gtk::Align::Center)
        .build();
    loading_row.add_suffix(&spinner);
    group.add(&loading_row);
    subpage.add(&group);

    dialog.push_preferences_subpage(&gettext("Chat Exceptions"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        group.remove(&loading_row);
        show_empty_exceptions_state(&group);
        return;
    };

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        group,
        #[weak]
        loading_row,
        async move {
            let result =
                tdlib::functions::get_chat_notification_settings_exceptions(None, false, client_id)
                    .await;

            let chat_ids = match result {
                Ok(tdlib::enums::Chats::Chats(chats)) => chats.chat_ids,
                Err(err) => {
                    group.remove(&loading_row);
                    dialog
                        .show_error_toast(&gettext("Failed to load notification exceptions"), &err);
                    show_empty_exceptions_state(&group);
                    return;
                }
            };

            let session_model = dialog.session_model();
            let mut entries = Vec::with_capacity(chat_ids.len());

            for chat_id in chat_ids {
                let chat_info = if let Some(chat) =
                    session_model.as_ref().and_then(|m| m.try_chat(chat_id))
                {
                    Some((chat.title(), chat.notification_settings().0))
                } else {
                    match tdlib::functions::get_chat(chat_id, client_id).await {
                        Ok(tdlib::enums::Chat::Chat(td_chat)) => {
                            Some((td_chat.title, td_chat.notification_settings))
                        }
                        Err(err) => {
                            log::warn!(
                                "Failed to fetch chat {chat_id} for notification exceptions: {err:?}"
                            );
                            None
                        }
                    }
                };

                if let Some((title, ns)) = chat_info {
                    entries.push((chat_id, title, ns));
                }
            }

            group.remove(&loading_row);

            if entries.is_empty() {
                show_empty_exceptions_state(&group);
                return;
            }

            let remaining = Rc::new(Cell::new(entries.len()));

            for (chat_id, title, ns) in entries {
                let row = adw::ActionRow::builder()
                    .title(title)
                    .subtitle(format_exception_subtitle(&ns))
                    .use_markup(false)
                    .activatable(false)
                    .build();

                let reset_button = gtk::Button::builder()
                    .label(gettext("Reset to Default"))
                    .valign(gtk::Align::Center)
                    .build();

                reset_button.connect_clicked(clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    group,
                    #[weak]
                    row,
                    #[weak]
                    reset_button,
                    #[strong]
                    remaining,
                    move |_| {
                        reset_button.set_sensitive(false);
                        let remaining = remaining.clone();
                        utils::spawn(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            group,
                            #[weak]
                            row,
                            #[weak]
                            reset_button,
                            async move {
                                match tdlib::functions::set_chat_notification_settings(
                                    chat_id,
                                    default_chat_notification_settings(),
                                    client_id,
                                )
                                .await
                                {
                                    Ok(()) => {
                                        group.remove(&row);
                                        let left = remaining.get().saturating_sub(1);
                                        remaining.set(left);
                                        if left == 0 {
                                            show_empty_exceptions_state(&group);
                                        }
                                        dialog.show_toast(&gettext(
                                            "Chat notification settings reset",
                                        ));
                                    }
                                    Err(err) => {
                                        reset_button.set_sensitive(true);
                                        dialog.show_error_toast(
                                            &gettext("Failed to reset chat notification settings"),
                                            &err,
                                        );
                                    }
                                }
                            }
                        ));
                    }
                ));

                row.add_suffix(&reset_button);
                group.add(&row);
            }
        }
    ));
}

fn show_empty_exceptions_state(group: &adw::PreferencesGroup) {
    let status = adw::StatusPage::builder()
        .icon_name("preferences-system-notifications-symbolic")
        .title(gettext("No notification exceptions"))
        .description(gettext(
            "Chats with custom notification settings will appear here.",
        ))
        .vexpand(true)
        .build();
    group.add(&status);
}

fn format_exception_subtitle(ns: &tdlib::types::ChatNotificationSettings) -> String {
    if !ns.use_default_mute_for {
        if ns.mute_for > 0 {
            gettext("Muted")
        } else {
            gettext("Unmuted")
        }
    } else {
        gettext("Custom settings")
    }
}

fn default_chat_notification_settings() -> tdlib::types::ChatNotificationSettings {
    tdlib::types::ChatNotificationSettings {
        use_default_mute_for: true,
        mute_for: 0,
        use_default_sound: true,
        sound_id: 0,
        use_default_show_preview: true,
        show_preview: true,
        use_default_mute_stories: true,
        mute_stories: false,
        use_default_story_sound: true,
        story_sound_id: 0,
        use_default_show_story_poster: true,
        show_story_poster: true,
        use_default_disable_pinned_message_notifications: true,
        disable_pinned_message_notifications: false,
        use_default_disable_mention_notifications: true,
        disable_mention_notifications: false,
    }
}

#[derive(Clone)]
struct ScopeControls {
    scope: tdlib::enums::NotificationSettingsScope,
    expander: glib::WeakRef<adw::ExpanderRow>,
    enabled_row: glib::WeakRef<adw::SwitchRow>,
    preview_row: glib::WeakRef<adw::SwitchRow>,
    stories_row: glib::WeakRef<adw::SwitchRow>,
    pinned_row: glib::WeakRef<adw::SwitchRow>,
    mentions_row: Option<glib::WeakRef<adw::SwitchRow>>,
    loading: Rc<Cell<bool>>,
    current: Rc<RefCell<Option<tdlib::types::ScopeNotificationSettings>>>,
}

impl ScopeControls {
    fn new(
        dialog: &PreferencesDialog,
        scope: tdlib::enums::NotificationSettingsScope,
        title: String,
        include_mentions: bool,
    ) -> (adw::ExpanderRow, Self) {
        let expander = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(gettext("Loading…"))
            .sensitive(false)
            .build();

        let enabled_row = adw::SwitchRow::builder()
            .title(gettext("Enable Notifications"))
            .build();
        let preview_row = adw::SwitchRow::builder()
            .title(gettext("Show Preview"))
            .build();
        let stories_row = adw::SwitchRow::builder()
            .title(gettext("Story Notifications"))
            .build();
        let pinned_row = adw::SwitchRow::builder()
            .title(gettext("Pinned Message Notifications"))
            .build();

        expander.add_row(&enabled_row);
        expander.add_row(&preview_row);
        expander.add_row(&stories_row);
        expander.add_row(&pinned_row);

        let mentions_row = if include_mentions {
            let row = adw::SwitchRow::builder()
                .title(gettext("Mention Notifications"))
                .build();
            expander.add_row(&row);
            Some(row)
        } else {
            None
        };

        let controls = Self {
            scope,
            expander: expander.downgrade(),
            enabled_row: enabled_row.downgrade(),
            preview_row: preview_row.downgrade(),
            stories_row: stories_row.downgrade(),
            pinned_row: pinned_row.downgrade(),
            mentions_row: mentions_row.as_ref().map(|r| r.downgrade()),
            loading: Rc::new(Cell::new(false)),
            current: Rc::new(RefCell::new(None)),
        };

        for row in [&enabled_row, &preview_row, &stories_row, &pinned_row] {
            row.connect_active_notify(clone!(
                #[weak]
                dialog,
                #[strong]
                controls,
                move |_| {
                    controls.save(&dialog);
                }
            ));
        }

        if let Some(row) = mentions_row {
            row.connect_active_notify(clone!(
                #[weak]
                dialog,
                #[strong]
                controls,
                move |_| {
                    controls.save(&dialog);
                }
            ));
        }

        (expander, controls)
    }

    fn load(&self, dialog: &PreferencesDialog) {
        let Some(client_id) = dialog.client_id() else {
            return;
        };

        let controls = self.clone();
        utils::spawn(clone!(
            #[weak]
            dialog,
            async move {
                match tdlib::functions::get_scope_notification_settings(
                    controls.scope.clone(),
                    client_id,
                )
                .await
                {
                    Ok(tdlib::enums::ScopeNotificationSettings::ScopeNotificationSettings(
                        settings,
                    )) => {
                        controls.apply(settings);
                    }
                    Err(err) => {
                        if let Some(expander) = controls.expander.upgrade() {
                            expander.set_subtitle(&gettext("Unavailable"));
                        }
                        dialog.show_error_toast(
                            &gettext("Failed to load notification settings"),
                            &err,
                        );
                    }
                }
            }
        ));
    }

    fn apply(&self, settings: tdlib::types::ScopeNotificationSettings) {
        self.loading.set(true);

        if let Some(expander) = self.expander.upgrade() {
            expander.set_subtitle(&scope_status_label(&settings));
            expander.set_sensitive(true);
        }
        if let Some(row) = self.enabled_row.upgrade() {
            row.set_active(settings.mute_for == 0);
        }
        if let Some(row) = self.preview_row.upgrade() {
            row.set_active(settings.show_preview);
        }
        if let Some(row) = self.stories_row.upgrade() {
            row.set_active(!settings.mute_stories);
        }
        if let Some(row) = self.pinned_row.upgrade() {
            row.set_active(!settings.disable_pinned_message_notifications);
        }
        if let Some(row) = self.mentions_row.as_ref().and_then(|r| r.upgrade()) {
            row.set_active(!settings.disable_mention_notifications);
        }

        self.current.replace(Some(settings));
        self.loading.set(false);
    }

    fn save(&self, dialog: &PreferencesDialog) {
        if self.loading.get() {
            return;
        }

        let Some(previous) = self.current.borrow().clone() else {
            return;
        };
        let Some(client_id) = dialog.client_id() else {
            return;
        };

        let mut updated = previous.clone();
        if let Some(row) = self.enabled_row.upgrade() {
            updated.mute_for = if row.is_active() { 0 } else { i32::MAX };
        }
        if let Some(row) = self.preview_row.upgrade() {
            updated.show_preview = row.is_active();
        }
        if let Some(row) = self.stories_row.upgrade() {
            let mute_stories = !row.is_active();
            if mute_stories != updated.mute_stories {
                updated.mute_stories = mute_stories;
                updated.use_default_mute_stories = false;
            }
        }
        if let Some(row) = self.pinned_row.upgrade() {
            updated.disable_pinned_message_notifications = !row.is_active();
        }
        if let Some(row) = self.mentions_row.as_ref().and_then(|r| r.upgrade()) {
            updated.disable_mention_notifications = !row.is_active();
        }

        self.current.replace(Some(updated.clone()));
        if let Some(expander) = self.expander.upgrade() {
            expander.set_subtitle(&scope_status_label(&updated));
        }

        let controls = self.clone();
        utils::spawn(clone!(
            #[weak]
            dialog,
            async move {
                if let Err(err) = tdlib::functions::set_scope_notification_settings(
                    controls.scope.clone(),
                    updated,
                    client_id,
                )
                .await
                {
                    controls.apply(previous);
                    dialog
                        .show_error_toast(&gettext("Failed to update notification settings"), &err);
                }
            }
        ));
    }
}

fn scope_status_label(settings: &tdlib::types::ScopeNotificationSettings) -> String {
    if settings.mute_for == 0 {
        gettext("Enabled")
    } else {
        gettext("Muted")
    }
}
