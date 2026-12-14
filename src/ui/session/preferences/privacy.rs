use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::i18n::{gettext_f, ngettext_f};
use crate::utils;

use super::{security_devices, PreferencesDialog};

struct PrivacyRuleSpec {
    title: &'static str,
    setting: tdlib::enums::UserPrivacySetting,
    allows_nobody: bool,
}

const PRIVACY_RULE_SPECS: &[PrivacyRuleSpec] = &[
    PrivacyRuleSpec {
        title: "Phone Number",
        setting: tdlib::enums::UserPrivacySetting::ShowPhoneNumber,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Last Seen & Online",
        setting: tdlib::enums::UserPrivacySetting::ShowStatus,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Profile Photos",
        setting: tdlib::enums::UserPrivacySetting::ShowProfilePhoto,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Bio",
        setting: tdlib::enums::UserPrivacySetting::ShowBio,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Date of Birth",
        setting: tdlib::enums::UserPrivacySetting::ShowBirthdate,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Forwarded Messages",
        setting: tdlib::enums::UserPrivacySetting::ShowLinkInForwardedMessages,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Calls",
        setting: tdlib::enums::UserPrivacySetting::AllowCalls,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Peer-to-Peer in Calls",
        setting: tdlib::enums::UserPrivacySetting::AllowPeerToPeerCalls,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Groups & Channels",
        setting: tdlib::enums::UserPrivacySetting::AllowChatInvites,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Voice & Video Messages",
        setting: tdlib::enums::UserPrivacySetting::AllowPrivateVoiceAndVideoNoteMessages,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Gifts",
        setting: tdlib::enums::UserPrivacySetting::AutosaveGifts,
        allows_nobody: true,
    },
    PrivacyRuleSpec {
        title: "Find Me by Phone Number",
        setting: tdlib::enums::UserPrivacySetting::AllowFindingByPhoneNumber,
        allows_nobody: false,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum BasePrivacyRule {
    Everybody,
    Contacts,
    Nobody,
    PremiumUsers,
    Bots,
}

pub(super) fn build_page(dialog: &PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("privacy")
        .title(gettext("Privacy"))
        .icon_name("security-high-symbolic")
        .build();

    page.add(&security_devices::build_security_group(dialog));
    page.add(&build_privacy_rules_group(dialog));
    page.add(&build_messages_read_receipts_group(dialog));
    page.add(&build_blocked_users_group(dialog));
    page.add(&build_auto_delete_account_group(dialog));

    page
}

fn build_privacy_rules_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Privacy Rules"))
        .description(gettext(
            "Control who can see your information and interact with you",
        ))
        .build();

    for spec in PRIVACY_RULE_SPECS {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&gettext(spec.title)))
            .subtitle(gettext("Loading…"))
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

        let cached_rules: Rc<RefCell<Option<tdlib::types::UserPrivacySettingRules>>> =
            Rc::new(RefCell::new(None));

        if let Some(client_id) = dialog.client_id() {
            let setting = spec.setting.clone();
            utils::spawn(clone!(
                #[weak]
                row,
                #[strong]
                cached_rules,
                async move {
                    match tdlib::functions::get_user_privacy_setting_rules(setting, client_id).await
                    {
                        Ok(tdlib::enums::UserPrivacySettingRules::UserPrivacySettingRules(
                            rules,
                        )) => {
                            row.set_subtitle(&format_rules_summary(&rules.rules));
                            cached_rules.replace(Some(rules));
                        }
                        Err(err) => {
                            log::warn!("Failed to load privacy rule {}: {err:?}", spec.title);
                            row.set_subtitle(&gettext("Unavailable"));
                        }
                    }
                }
            ));
        } else {
            row.set_subtitle(&gettext("Unavailable"));
        }

        row.connect_activated(clone!(
            #[weak]
            dialog,
            #[strong]
            cached_rules,
            move |main_row| {
                open_rule_editor(&dialog, main_row, spec, cached_rules.clone());
            }
        ));

        group.add(&row);
    }

    group
}

fn classify_rules(
    rules: &[tdlib::enums::UserPrivacySettingRule],
) -> (BasePrivacyRule, usize, usize) {
    use tdlib::enums::UserPrivacySettingRule::*;

    let mut base = BasePrivacyRule::Nobody;
    let mut allowed = 0usize;
    let mut restricted = 0usize;

    for rule in rules {
        match rule {
            AllowAll => base = BasePrivacyRule::Everybody,
            AllowContacts => base = BasePrivacyRule::Contacts,
            RestrictAll => base = BasePrivacyRule::Nobody,
            AllowPremiumUsers => base = BasePrivacyRule::PremiumUsers,
            AllowBots => base = BasePrivacyRule::Bots,
            AllowUsers(data) => allowed += data.user_ids.len(),
            AllowChatMembers(data) => allowed += data.chat_ids.len(),
            RestrictUsers(data) => restricted += data.user_ids.len(),
            RestrictChatMembers(data) => restricted += data.chat_ids.len(),
            RestrictContacts | RestrictBots => {}
        }
    }

    (base, allowed, restricted)
}

fn format_rules_summary(rules: &[tdlib::enums::UserPrivacySettingRule]) -> String {
    let (base, allowed, restricted) = classify_rules(rules);
    let base_label = match base {
        BasePrivacyRule::Everybody => gettext("Everybody"),
        BasePrivacyRule::Contacts => gettext("My Contacts"),
        BasePrivacyRule::Nobody => gettext("Nobody"),
        BasePrivacyRule::PremiumUsers => gettext("Telegram Premium"),
        BasePrivacyRule::Bots => gettext("Bots"),
    };

    match (allowed, restricted) {
        (0, 0) => base_label,
        (a, 0) => format!("{base_label} (+{a})"),
        (0, r) => format!("{base_label} (-{r})"),
        (a, r) => format!("{base_label} (+{a} / -{r})"),
    }
}

fn collect_exception_rules(
    rules: &[tdlib::enums::UserPrivacySettingRule],
) -> Vec<tdlib::enums::UserPrivacySettingRule> {
    use tdlib::enums::UserPrivacySettingRule::*;

    rules
        .iter()
        .filter(|rule| {
            matches!(
                rule,
                AllowUsers(_) | AllowChatMembers(_) | RestrictUsers(_) | RestrictChatMembers(_)
            )
        })
        .cloned()
        .collect()
}

fn build_updated_rules(
    existing: &[tdlib::enums::UserPrivacySettingRule],
    base_rule: tdlib::enums::UserPrivacySettingRule,
    keep_exceptions: bool,
) -> tdlib::types::UserPrivacySettingRules {
    let mut rules = if keep_exceptions {
        collect_exception_rules(existing)
    } else {
        Vec::new()
    };
    rules.push(base_rule);
    tdlib::types::UserPrivacySettingRules { rules }
}

fn base_to_td_rule(base: BasePrivacyRule) -> tdlib::enums::UserPrivacySettingRule {
    match base {
        BasePrivacyRule::Everybody => tdlib::enums::UserPrivacySettingRule::AllowAll,
        BasePrivacyRule::Contacts => tdlib::enums::UserPrivacySettingRule::AllowContacts,
        BasePrivacyRule::Nobody => tdlib::enums::UserPrivacySettingRule::RestrictAll,
        BasePrivacyRule::PremiumUsers => tdlib::enums::UserPrivacySettingRule::AllowPremiumUsers,
        BasePrivacyRule::Bots => tdlib::enums::UserPrivacySettingRule::AllowBots,
    }
}

fn open_rule_editor(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    spec: &'static PrivacyRuleSpec,
    cached_rules: Rc<RefCell<Option<tdlib::types::UserPrivacySettingRules>>>,
) {
    let subpage = adw::PreferencesPage::new();

    let options_group = adw::PreferencesGroup::builder()
        .title(gettext("Who Can Access"))
        .build();
    if !spec.allows_nobody {
        options_group.set_description(Some(&gettext(
            "You can allow everyone or only your contacts to find you by your phone number.",
        )));
    }

    let everybody_check = gtk::CheckButton::new();
    let contacts_check = gtk::CheckButton::builder().group(&everybody_check).build();
    let nobody_check = if spec.allows_nobody {
        Some(gtk::CheckButton::builder().group(&everybody_check).build())
    } else {
        None
    };

    let everybody_row = adw::ActionRow::builder()
        .title(gettext("Everybody"))
        .activatable_widget(&everybody_check)
        .build();
    everybody_row.add_prefix(&everybody_check);
    options_group.add(&everybody_row);

    let contacts_row = adw::ActionRow::builder()
        .title(gettext("My Contacts"))
        .activatable_widget(&contacts_check)
        .build();
    contacts_row.add_prefix(&contacts_check);
    options_group.add(&contacts_row);

    let nobody_row = nobody_check.as_ref().map(|nobody| {
        let row = adw::ActionRow::builder()
            .title(gettext("Nobody"))
            .activatable_widget(nobody)
            .build();
        row.add_prefix(nobody);
        options_group.add(&row);
        row
    });

    subpage.add(&options_group);

    let exceptions_group = adw::PreferencesGroup::builder()
        .title(gettext("Exceptions"))
        .build();

    let allow_row = adw::ActionRow::builder()
        .title(gettext("Always Allow"))
        .subtitle(gettext("None"))
        .use_markup(false)
        .build();
    let restrict_row = adw::ActionRow::builder()
        .title(gettext("Never Allow"))
        .subtitle(gettext("None"))
        .use_markup(false)
        .build();
    let clear_row = adw::ButtonRow::builder()
        .title(gettext("Clear All Exceptions"))
        .visible(false)
        .build();
    clear_row.add_css_class("destructive-action");

    exceptions_group.add(&allow_row);
    exceptions_group.add(&restrict_row);
    exceptions_group.add(&clear_row);
    subpage.add(&exceptions_group);

    let is_updating = Rc::new(Cell::new(false));
    let nobody_check_weak = nobody_check.as_ref().map(|c| c.downgrade());

    let sync_editor: Rc<dyn Fn(&tdlib::types::UserPrivacySettingRules)> = Rc::new(clone!(
        #[weak]
        dialog,
        #[weak]
        everybody_check,
        #[weak]
        contacts_check,
        #[weak]
        allow_row,
        #[weak]
        restrict_row,
        #[weak]
        clear_row,
        #[strong]
        is_updating,
        move |rules: &tdlib::types::UserPrivacySettingRules| {
            is_updating.set(true);
            let nobody_check = nobody_check_weak.as_ref().and_then(|w| w.upgrade());
            let (base, allowed, restricted) = classify_rules(&rules.rules);
            match base {
                BasePrivacyRule::Everybody => everybody_check.set_active(true),
                BasePrivacyRule::Contacts => contacts_check.set_active(true),
                BasePrivacyRule::Nobody => {
                    if let Some(ref nobody) = nobody_check {
                        nobody.set_active(true);
                    }
                }
                BasePrivacyRule::PremiumUsers | BasePrivacyRule::Bots => {
                    everybody_check.set_active(false);
                    contacts_check.set_active(false);
                    if let Some(ref nobody) = nobody_check {
                        nobody.set_active(false);
                    }
                }
            }

            allow_row.set_subtitle(&format_exception_count(allowed));
            restrict_row.set_subtitle(&format_exception_count(restricted));
            clear_row.set_visible(allowed > 0 || restricted > 0);
            is_updating.set(false);

            if allowed > 0 || restricted > 0 {
                resolve_exception_summaries(&dialog, &rules.rules, &allow_row, &restrict_row);
            }
        }
    ));

    if let Some(ref rules) = *cached_rules.borrow() {
        sync_editor(rules);
    } else if let Some(client_id) = dialog.client_id() {
        is_updating.set(true);
        everybody_row.set_sensitive(false);
        contacts_row.set_sensitive(false);
        if let Some(ref row) = nobody_row {
            row.set_sensitive(false);
        }

        let sync_editor = sync_editor.clone();
        let setting = spec.setting.clone();
        let nobody_row_weak = nobody_row.as_ref().map(|r| r.downgrade());
        utils::spawn(clone!(
            #[weak]
            dialog,
            #[weak]
            main_row,
            #[weak]
            options_group,
            #[weak]
            everybody_row,
            #[weak]
            contacts_row,
            #[strong]
            cached_rules,
            #[strong]
            is_updating,
            async move {
                match tdlib::functions::get_user_privacy_setting_rules(setting, client_id).await {
                    Ok(tdlib::enums::UserPrivacySettingRules::UserPrivacySettingRules(rules)) => {
                        main_row.set_subtitle(&format_rules_summary(&rules.rules));
                        cached_rules.replace(Some(rules.clone()));
                        sync_editor(&rules);
                        everybody_row.set_sensitive(true);
                        contacts_row.set_sensitive(true);
                        if let Some(row) = nobody_row_weak.as_ref().and_then(|w| w.upgrade()) {
                            row.set_sensitive(true);
                        }
                    }
                    Err(err) => {
                        is_updating.set(false);
                        log::warn!("Failed to load privacy rule {}: {err:?}", spec.title);
                        main_row.set_subtitle(&gettext("Unavailable"));
                        options_group.set_description(Some(&gettext(
                            "Could not load this setting. Please go back and try again.",
                        )));
                        dialog.show_error_toast(&gettext("Failed to load privacy setting"), &err);
                    }
                }
            }
        ));
    } else {
        everybody_row.set_sensitive(false);
        contacts_row.set_sensitive(false);
        if let Some(ref row) = nobody_row {
            row.set_sensitive(false);
        }
        options_group.set_description(Some(&gettext("Unavailable while signed out.")));
    }

    let wire_base_check =
        |check: &gtk::CheckButton, base_rule: tdlib::enums::UserPrivacySettingRule| {
            let sync_editor = sync_editor.clone();
            check.connect_active_notify(clone!(
                #[weak]
                dialog,
                #[weak]
                main_row,
                #[strong]
                cached_rules,
                #[strong]
                is_updating,
                move |btn| {
                    if is_updating.get() || !btn.is_active() {
                        return;
                    }
                    let Some(client_id) = dialog.client_id() else {
                        return;
                    };

                    let prev_rules = cached_rules.borrow().clone().unwrap_or_default();
                    let new_rules = build_updated_rules(&prev_rules.rules, base_rule.clone(), true);
                    let setting = spec.setting.clone();
                    let sync_editor = sync_editor.clone();

                    utils::spawn(clone!(
                        #[weak]
                        dialog,
                        #[weak]
                        main_row,
                        #[strong]
                        cached_rules,
                        async move {
                            match tdlib::functions::set_user_privacy_setting_rules(
                                setting,
                                new_rules.clone(),
                                client_id,
                            )
                            .await
                            {
                                Ok(()) => {
                                    main_row.set_subtitle(&format_rules_summary(&new_rules.rules));
                                    cached_rules.replace(Some(new_rules));
                                }
                                Err(err) => {
                                    dialog.show_error_toast(
                                        &gettext("Failed to update privacy setting"),
                                        &err,
                                    );
                                    sync_editor(&prev_rules);
                                }
                            }
                        }
                    ));
                }
            ));
        };

    wire_base_check(
        &everybody_check,
        tdlib::enums::UserPrivacySettingRule::AllowAll,
    );
    wire_base_check(
        &contacts_check,
        tdlib::enums::UserPrivacySettingRule::AllowContacts,
    );
    if let Some(ref nobody) = nobody_check {
        wire_base_check(nobody, tdlib::enums::UserPrivacySettingRule::RestrictAll);
    }

    clear_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[strong]
        cached_rules,
        move |_| {
            let alert = adw::AlertDialog::builder()
                .heading(gettext("Clear All Exceptions?"))
                .body(gettext(
                    "All always-allow and never-allow user and chat exceptions for this setting will be removed.",
                ))
                .build();
            alert.add_response("cancel", &gettext("Cancel"));
            alert.add_response("clear", &gettext("Clear"));
            alert.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));
            alert.set_close_response("cancel");

            let sync_editor = sync_editor.clone();
            alert.connect_response(
                Some("clear"),
                clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    main_row,
                    #[strong]
                    cached_rules,
                    move |_, _| {
                        let Some(client_id) = dialog.client_id() else {
                            return;
                        };
                        let prev_rules = cached_rules.borrow().clone().unwrap_or_default();
                        let (base, _, _) = classify_rules(&prev_rules.rules);
                        let new_rules =
                            build_updated_rules(&prev_rules.rules, base_to_td_rule(base), false);
                        let setting = spec.setting.clone();
                        let sync_editor = sync_editor.clone();

                        utils::spawn(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            main_row,
                            #[strong]
                            cached_rules,
                            async move {
                                match tdlib::functions::set_user_privacy_setting_rules(
                                    setting,
                                    new_rules.clone(),
                                    client_id,
                                )
                                .await
                                {
                                    Ok(()) => {
                                        main_row
                                            .set_subtitle(&format_rules_summary(&new_rules.rules));
                                        cached_rules.replace(Some(new_rules.clone()));
                                        sync_editor(&new_rules);
                                        dialog.show_toast(&gettext("Exceptions cleared"));
                                    }
                                    Err(err) => {
                                        dialog.show_error_toast(
                                            &gettext("Failed to clear exceptions"),
                                            &err,
                                        );
                                    }
                                }
                            }
                        ));
                    }
                ),
            );
            alert.present(Some(&dialog));
        }
    ));

    dialog.push_preferences_subpage(&gettext(spec.title), &subpage);
}

fn format_exception_count(count: usize) -> String {
    if count == 0 {
        gettext("None")
    } else {
        ngettext_f(
            "{num} exception",
            "{num} exceptions",
            count as u32,
            &[("num", &count.to_string())],
        )
    }
}

fn resolve_exception_summaries(
    dialog: &PreferencesDialog,
    rules: &[tdlib::enums::UserPrivacySettingRule],
    allow_row: &adw::ActionRow,
    restrict_row: &adw::ActionRow,
) {
    use tdlib::enums::UserPrivacySettingRule::*;

    let Some(client_id) = dialog.client_id() else {
        return;
    };

    let mut allow_senders = Vec::new();
    let mut restrict_senders = Vec::new();

    for rule in rules {
        match rule {
            AllowUsers(data) => {
                for &user_id in &data.user_ids {
                    allow_senders.push(tdlib::enums::MessageSender::User(
                        tdlib::types::MessageSenderUser { user_id },
                    ));
                }
            }
            AllowChatMembers(data) => {
                for &chat_id in &data.chat_ids {
                    allow_senders.push(tdlib::enums::MessageSender::Chat(
                        tdlib::types::MessageSenderChat { chat_id },
                    ));
                }
            }
            RestrictUsers(data) => {
                for &user_id in &data.user_ids {
                    restrict_senders.push(tdlib::enums::MessageSender::User(
                        tdlib::types::MessageSenderUser { user_id },
                    ));
                }
            }
            RestrictChatMembers(data) => {
                for &chat_id in &data.chat_ids {
                    restrict_senders.push(tdlib::enums::MessageSender::Chat(
                        tdlib::types::MessageSenderChat { chat_id },
                    ));
                }
            }
            _ => {}
        }
    }

    if !allow_senders.is_empty() {
        spawn_exception_row_summary(dialog, allow_senders, allow_row, client_id);
    }
    if !restrict_senders.is_empty() {
        spawn_exception_row_summary(dialog, restrict_senders, restrict_row, client_id);
    }
}

fn spawn_exception_row_summary(
    dialog: &PreferencesDialog,
    senders: Vec<tdlib::enums::MessageSender>,
    row: &adw::ActionRow,
    client_id: i32,
) {
    const MAX_PREVIEW_NAMES: usize = 4;

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        row,
        async move {
            let total = senders.len();
            let mut names = Vec::with_capacity(total.min(MAX_PREVIEW_NAMES));
            for sender in senders.into_iter().take(MAX_PREVIEW_NAMES) {
                let (title, _) = resolve_sender_info(&dialog, &sender, client_id).await;
                names.push(title);
            }
            let summary = if total > MAX_PREVIEW_NAMES {
                gettext_f(
                    "{names} and {count} more",
                    &[
                        ("names", &names.join(", ")),
                        ("count", &(total - MAX_PREVIEW_NAMES).to_string()),
                    ],
                )
            } else {
                names.join(", ")
            };
            row.set_subtitle(&summary);
        }
    ));
}

fn build_messages_read_receipts_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext("Messages & Read Receipts")))
        .build();

    let read_date_row = adw::SwitchRow::builder()
        .title(gettext("Show Read Date in Private Chats"))
        .subtitle(gettext(
            "Allow others to see the exact time you read their messages",
        ))
        .sensitive(false)
        .build();

    let new_chat_row = adw::SwitchRow::builder()
        .title(glib::markup_escape_text(&gettext(
            "Allow New Chats Only From Contacts & Premium",
        )))
        .subtitle(gettext(
            "Restrict non-contacts from starting new conversations with you",
        ))
        .sensitive(false)
        .build();

    let is_loading_read_date = Rc::new(Cell::new(false));
    let is_loading_new_chat = Rc::new(Cell::new(false));
    let saved_paid_star_count = Rc::new(Cell::new(0i64));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[weak]
            read_date_row,
            #[strong]
            is_loading_read_date,
            async move {
                match tdlib::functions::get_read_date_privacy_settings(client_id).await {
                    Ok(tdlib::enums::ReadDatePrivacySettings::ReadDatePrivacySettings(
                        settings,
                    )) => {
                        is_loading_read_date.set(true);
                        read_date_row.set_active(settings.show_read_date);
                        read_date_row.set_sensitive(true);
                        is_loading_read_date.set(false);
                    }
                    Err(err) => {
                        log::warn!("Failed to load read date privacy settings: {err:?}");
                        read_date_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));

        utils::spawn(clone!(
            #[weak]
            new_chat_row,
            #[strong]
            is_loading_new_chat,
            #[strong]
            saved_paid_star_count,
            async move {
                match tdlib::functions::get_new_chat_privacy_settings(client_id).await {
                    Ok(tdlib::enums::NewChatPrivacySettings::NewChatPrivacySettings(settings)) => {
                        is_loading_new_chat.set(true);
                        saved_paid_star_count.set(settings.incoming_paid_message_star_count);
                        new_chat_row.set_active(!settings.allow_new_chats_from_unknown_users);
                        new_chat_row.set_sensitive(true);
                        is_loading_new_chat.set(false);
                    }
                    Err(err) => {
                        log::warn!("Failed to load new chat privacy settings: {err:?}");
                        new_chat_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));
    }

    read_date_row.connect_active_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        is_loading_read_date,
        move |row| {
            if is_loading_read_date.get() {
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let show_read_date = row.is_active();

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                is_loading_read_date,
                async move {
                    let settings = tdlib::types::ReadDatePrivacySettings { show_read_date };
                    if let Err(err) =
                        tdlib::functions::set_read_date_privacy_settings(settings, client_id).await
                    {
                        dialog
                            .show_error_toast(&gettext("Failed to update read date privacy"), &err);
                        is_loading_read_date.set(true);
                        row.set_active(!show_read_date);
                        is_loading_read_date.set(false);
                    }
                }
            ));
        }
    ));

    new_chat_row.connect_active_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        is_loading_new_chat,
        #[strong]
        saved_paid_star_count,
        move |row| {
            if is_loading_new_chat.get() {
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };
            let only_contacts_and_premium = row.is_active();
            let allow_unknown = !only_contacts_and_premium;
            let star_count = if allow_unknown {
                saved_paid_star_count.get()
            } else {
                0
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                row,
                #[strong]
                is_loading_new_chat,
                async move {
                    let settings = tdlib::types::NewChatPrivacySettings {
                        allow_new_chats_from_unknown_users: allow_unknown,
                        incoming_paid_message_star_count: star_count,
                    };
                    if let Err(err) =
                        tdlib::functions::set_new_chat_privacy_settings(settings, client_id).await
                    {
                        dialog
                            .show_error_toast(&gettext("Failed to update new chat privacy"), &err);
                        is_loading_new_chat.set(true);
                        row.set_active(!only_contacts_and_premium);
                        is_loading_new_chat.set(false);
                    }
                }
            ));
        }
    ));

    group.add(&read_date_row);
    group.add(&new_chat_row);
    group
}

fn build_blocked_users_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Blocked Users"))
        .build();

    let blocked_row = adw::ActionRow::builder()
        .title(gettext("Blocked Users"))
        .subtitle(gettext("Loading…"))
        .activatable(true)
        .build();
    blocked_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));

    let blocked_count = Rc::new(Cell::new(0i32));

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[weak]
            blocked_row,
            #[strong]
            blocked_count,
            async move {
                match tdlib::functions::get_blocked_message_senders(
                    tdlib::enums::BlockList::Main,
                    0,
                    1,
                    client_id,
                )
                .await
                {
                    Ok(tdlib::enums::MessageSenders::MessageSenders(senders)) => {
                        blocked_count.set(senders.total_count);
                        update_blocked_count_subtitle(&blocked_row, senders.total_count);
                    }
                    Err(err) => {
                        log::warn!("Failed to load blocked users count: {err:?}");
                        blocked_row.set_subtitle(&gettext("Unavailable"));
                    }
                }
            }
        ));
    } else {
        blocked_row.set_subtitle(&gettext("Unavailable"));
    }

    blocked_row.connect_activated(clone!(
        #[weak]
        dialog,
        #[strong]
        blocked_count,
        move |row| {
            open_blocked_users_subpage(&dialog, row, &blocked_count);
        }
    ));

    group.add(&blocked_row);
    group
}

fn update_blocked_count_subtitle(row: &adw::ActionRow, count: i32) {
    if count <= 0 {
        row.set_subtitle(&gettext("None"));
    } else {
        row.set_subtitle(&ngettext_f(
            "{num} blocked account",
            "{num} blocked accounts",
            count as u32,
            &[("num", &count.to_string())],
        ));
    }
}

fn build_empty_blocked_row() -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(gettext("No Blocked Users"))
        .subtitle(gettext("Users and chats you block will appear here"))
        .sensitive(false)
        .build()
}

fn open_blocked_users_subpage(
    dialog: &PreferencesDialog,
    main_row: &adw::ActionRow,
    blocked_count: &Rc<Cell<i32>>,
) {
    let subpage = adw::PreferencesPage::new();
    let list_group = adw::PreferencesGroup::builder()
        .title(gettext("Blocked Accounts"))
        .build();

    let loading_row = adw::ActionRow::builder()
        .title(gettext("Loading…"))
        .sensitive(false)
        .build();
    list_group.add(&loading_row);
    subpage.add(&list_group);

    dialog.push_preferences_subpage(&gettext("Blocked Users"), &subpage);

    let Some(client_id) = dialog.client_id() else {
        list_group.remove(&loading_row);
        list_group.add(&build_empty_blocked_row());
        return;
    };

    utils::spawn(clone!(
        #[weak]
        dialog,
        #[weak]
        main_row,
        #[weak]
        list_group,
        #[weak]
        loading_row,
        #[strong]
        blocked_count,
        async move {
            match tdlib::functions::get_blocked_message_senders(
                tdlib::enums::BlockList::Main,
                0,
                100,
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::MessageSenders::MessageSenders(senders)) => {
                    list_group.remove(&loading_row);
                    blocked_count.set(senders.total_count);
                    update_blocked_count_subtitle(&main_row, senders.total_count);

                    if senders.senders.is_empty() {
                        list_group.add(&build_empty_blocked_row());
                        return;
                    }

                    let remaining_rows = Rc::new(Cell::new(senders.senders.len()));
                    for sender in senders.senders {
                        let row = adw::ActionRow::builder()
                            .title(gettext("Loading…"))
                            .use_markup(false)
                            .build();
                        let avatar = adw::Avatar::new(36, None, true);
                        row.add_prefix(&avatar);

                        let unblock_button = gtk::Button::builder()
                            .label(gettext("Unblock"))
                            .valign(gtk::Align::Center)
                            .build();
                        row.add_suffix(&unblock_button);
                        list_group.add(&row);

                        let sender_for_resolve = sender.clone();
                        utils::spawn(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            row,
                            #[weak]
                            avatar,
                            async move {
                                let (title, subtitle) =
                                    resolve_sender_info(&dialog, &sender_for_resolve, client_id)
                                        .await;
                                row.set_title(&title);
                                if !subtitle.is_empty() {
                                    row.set_subtitle(&subtitle);
                                }
                                avatar.set_text(Some(&title));
                            }
                        ));

                        unblock_button.connect_clicked(clone!(
                            #[weak]
                            dialog,
                            #[weak]
                            main_row,
                            #[weak]
                            list_group,
                            #[weak]
                            row,
                            #[strong]
                            blocked_count,
                            #[strong]
                            remaining_rows,
                            move |btn| {
                                btn.set_sensitive(false);
                                let sender_to_unblock = sender.clone();
                                utils::spawn(clone!(
                                    #[weak]
                                    dialog,
                                    #[weak]
                                    main_row,
                                    #[weak]
                                    list_group,
                                    #[weak]
                                    row,
                                    #[weak]
                                    btn,
                                    #[strong]
                                    blocked_count,
                                    #[strong]
                                    remaining_rows,
                                    async move {
                                        match tdlib::functions::set_message_sender_block_list(
                                            sender_to_unblock,
                                            None,
                                            client_id,
                                        )
                                        .await
                                        {
                                            Ok(()) => {
                                                list_group.remove(&row);
                                                let next_count =
                                                    (blocked_count.get() - 1).max(0);
                                                blocked_count.set(next_count);
                                                update_blocked_count_subtitle(
                                                    &main_row, next_count,
                                                );

                                                let next_remaining =
                                                    remaining_rows.get().saturating_sub(1);
                                                remaining_rows.set(next_remaining);
                                                if next_remaining == 0 {
                                                    if next_count == 0 {
                                                        list_group.add(&build_empty_blocked_row());
                                                    } else {
                                                        list_group.add(
                                                            &adw::ActionRow::builder()
                                                                .title(gettext(
                                                                    "More blocked accounts remain",
                                                                ))
                                                                .subtitle(gettext(
                                                                    "Reopen this page to load the next batch",
                                                                ))
                                                                .sensitive(false)
                                                                .build(),
                                                        );
                                                    }
                                                }
                                                dialog.show_toast(&gettext("Unblocked"));
                                            }
                                            Err(err) => {
                                                btn.set_sensitive(true);
                                                dialog.show_error_toast(
                                                    &gettext("Failed to unblock"),
                                                    &err,
                                                );
                                            }
                                        }
                                    }
                                ));
                            }
                        ));
                    }
                }
                Err(err) => {
                    list_group.remove(&loading_row);
                    dialog.show_error_toast(&gettext("Failed to load blocked users"), &err);
                    list_group.add(
                        &adw::ActionRow::builder()
                            .title(gettext("Failed to load blocked users"))
                            .sensitive(false)
                            .build(),
                    );
                }
            }
        }
    ));
}

async fn resolve_sender_info(
    dialog: &PreferencesDialog,
    sender: &tdlib::enums::MessageSender,
    client_id: i32,
) -> (String, String) {
    match sender {
        tdlib::enums::MessageSender::User(data) => {
            match tdlib::functions::get_user(data.user_id, client_id).await {
                Ok(tdlib::enums::User::User(user)) => {
                    let title = if matches!(user.r#type, tdlib::enums::UserType::Deleted) {
                        gettext("Deleted Account")
                    } else {
                        let full = format!("{} {}", user.first_name, user.last_name)
                            .trim()
                            .to_string();
                        if !full.is_empty() {
                            full
                        } else if let Some(username) = user
                            .usernames
                            .as_ref()
                            .map(|u| u.editable_username.as_str())
                            .filter(|u| !u.is_empty())
                        {
                            format!("@{username}")
                        } else {
                            format!("User {}", data.user_id)
                        }
                    };

                    let subtitle = user
                        .usernames
                        .as_ref()
                        .map(|u| u.editable_username.as_str())
                        .filter(|u| !u.is_empty())
                        .map(|u| format!("@{u}"))
                        .or_else(|| {
                            (!user.phone_number.is_empty())
                                .then(|| format!("+{}", user.phone_number))
                        })
                        .unwrap_or_default();

                    (title, subtitle)
                }
                Err(_) => (format!("User {}", data.user_id), String::new()),
            }
        }
        tdlib::enums::MessageSender::Chat(data) => {
            if let Some(chat) = dialog
                .session_model()
                .and_then(|model| model.try_chat(data.chat_id))
            {
                return (chat.title(), gettext("Chat"));
            }

            match tdlib::functions::get_chat(data.chat_id, client_id).await {
                Ok(tdlib::enums::Chat::Chat(chat)) => (chat.title, gettext("Chat")),
                Err(_) => (format!("Chat {}", data.chat_id), String::new()),
            }
        }
    }
}

struct DurationCombo {
    row: glib::WeakRef<adw::ComboRow>,
    string_list: gtk::StringList,
    values: Rc<RefCell<Vec<i32>>>,
    is_loading: Rc<Cell<bool>>,
    last_selected: Rc<Cell<u32>>,
}

impl DurationCombo {
    fn new(
        title: String,
        subtitle: Option<String>,
        options: &[(i32, String)],
    ) -> (adw::ComboRow, Rc<Self>) {
        let labels: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
        let string_list = gtk::StringList::new(&labels);
        let values: Vec<i32> = options.iter().map(|(val, _)| *val).collect();

        let builder = adw::ComboRow::builder()
            .title(title)
            .model(&string_list)
            .use_markup(false)
            .sensitive(false);
        let row = if let Some(sub) = subtitle {
            builder.subtitle(sub).build()
        } else {
            builder.build()
        };

        let state = Rc::new(Self {
            row: row.downgrade(),
            string_list,
            values: Rc::new(RefCell::new(values)),
            is_loading: Rc::new(Cell::new(false)),
            last_selected: Rc::new(Cell::new(0)),
        });
        (row, state)
    }

    fn apply_loaded_value(&self, value: i32, custom_label: impl FnOnce(i32) -> String) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        self.is_loading.set(true);
        let idx = {
            let mut vals = self.values.borrow_mut();
            if let Some(pos) = vals.iter().position(|&v| v == value) {
                pos as u32
            } else {
                vals.push(value);
                self.string_list.append(&custom_label(value));
                (vals.len() - 1) as u32
            }
        };
        row.set_selected(idx);
        row.set_sensitive(true);
        self.last_selected.set(idx);
        self.is_loading.set(false);
    }

    fn revert(&self, prev_idx: u32) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        self.is_loading.set(true);
        row.set_selected(prev_idx);
        self.last_selected.set(prev_idx);
        self.is_loading.set(false);
    }

    fn commit(&self, idx: u32) {
        self.last_selected.set(idx);
    }
}

fn build_auto_delete_account_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&gettext(
            "Auto-Delete & Account Lifetime",
        )))
        .build();

    let auto_delete_options = [
        (0, gettext("Off")),
        (86400, gettext("1 Day")),
        (604800, gettext("1 Week")),
        (2678400, gettext("1 Month")),
        (7948800, gettext("3 Months")),
        (15811200, gettext("6 Months")),
        (31536000, gettext("1 Year")),
    ];
    let (auto_delete_row, auto_delete) = DurationCombo::new(
        gettext("Auto-Delete Messages"),
        Some(gettext(
            "Automatically delete messages in new chats started by you",
        )),
        &auto_delete_options,
    );

    let account_ttl_options = [
        (30, gettext("1 Month")),
        (90, gettext("3 Months")),
        (180, gettext("6 Months")),
        (365, gettext("12 Months")),
        (548, gettext("18 Months")),
        (730, gettext("24 Months")),
    ];
    let (account_ttl_row, account_ttl) = DurationCombo::new(
        gettext("If Away For"),
        Some(gettext(
            "Delete your account automatically after this period of inactivity",
        )),
        &account_ttl_options,
    );

    if let Some(client_id) = dialog.client_id() {
        utils::spawn(clone!(
            #[strong]
            auto_delete,
            async move {
                match tdlib::functions::get_default_message_auto_delete_time(client_id).await {
                    Ok(tdlib::enums::MessageAutoDeleteTime::MessageAutoDeleteTime(data)) => {
                        auto_delete.apply_loaded_value(data.time, utils::human_friendly_duration);
                    }
                    Err(err) => {
                        log::warn!("Failed to load default message auto-delete time: {err:?}");
                    }
                }
            }
        ));

        utils::spawn(clone!(
            #[strong]
            account_ttl,
            async move {
                match tdlib::functions::get_account_ttl(client_id).await {
                    Ok(tdlib::enums::AccountTtl::AccountTtl(ttl)) => {
                        account_ttl.apply_loaded_value(ttl.days, |days| {
                            ngettext_f(
                                "{num} day",
                                "{num} days",
                                days.max(0) as u32,
                                &[("num", &days.to_string())],
                            )
                        });
                    }
                    Err(err) => {
                        log::warn!("Failed to load account TTL: {err:?}");
                    }
                }
            }
        ));
    }

    auto_delete_row.connect_selected_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        auto_delete,
        move |row| {
            if auto_delete.is_loading.get() {
                return;
            }
            let idx = row.selected();
            let prev_idx = auto_delete.last_selected.get();
            if idx == prev_idx {
                return;
            }
            let Some(time) = auto_delete.values.borrow().get(idx as usize).copied() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                auto_delete.revert(prev_idx);
                return;
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[strong]
                auto_delete,
                async move {
                    let msg_ttl = tdlib::types::MessageAutoDeleteTime { time };
                    match tdlib::functions::set_default_message_auto_delete_time(msg_ttl, client_id)
                        .await
                    {
                        Ok(()) => auto_delete.commit(idx),
                        Err(err) => {
                            dialog.show_error_toast(
                                &gettext("Failed to update auto-delete timer"),
                                &err,
                            );
                            auto_delete.revert(prev_idx);
                        }
                    }
                }
            ));
        }
    ));

    account_ttl_row.connect_selected_notify(clone!(
        #[weak]
        dialog,
        #[strong]
        account_ttl,
        move |row| {
            if account_ttl.is_loading.get() {
                return;
            }
            let idx = row.selected();
            let prev_idx = account_ttl.last_selected.get();
            if idx == prev_idx {
                return;
            }
            let Some(days) = account_ttl.values.borrow().get(idx as usize).copied() else {
                return;
            };
            let Some(client_id) = dialog.client_id() else {
                account_ttl.revert(prev_idx);
                return;
            };

            utils::spawn(clone!(
                #[weak]
                dialog,
                #[strong]
                account_ttl,
                async move {
                    let ttl = tdlib::types::AccountTtl { days };
                    match tdlib::functions::set_account_ttl(ttl, client_id).await {
                        Ok(()) => account_ttl.commit(idx),
                        Err(err) => {
                            dialog.show_error_toast(
                                &gettext("Failed to update account lifetime"),
                                &err,
                            );
                            account_ttl.revert(prev_idx);
                        }
                    }
                }
            ));
        }
    ));

    group.add(&auto_delete_row);
    group.add(&account_ttl_row);
    group
}
