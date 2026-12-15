use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::super::{form_kit, PreferencesDialog};
use super::blocked::resolve_sender_info;
use crate::i18n::{gettext_f, ngettext_f};
use crate::model;
use crate::utils;

pub(super) struct PrivacyRuleSpec {
    pub(super) title: &'static str,
    pub(super) setting: tdlib::enums::UserPrivacySetting,
    pub(super) allows_nobody: bool,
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

pub(super) fn build_privacy_rules_group(dialog: &PreferencesDialog) -> adw::PreferencesGroup {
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
                    match model::SettingsDomain::new(client_id)
                        .get_user_privacy_setting_rules(setting)
                        .await
                    {
                        Ok(rules) => {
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
                match model::SettingsDomain::new(client_id)
                    .get_user_privacy_setting_rules(setting)
                    .await
                {
                    Ok(rules) => {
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
                            match model::SettingsDomain::new(client_id)
                                .set_user_privacy_setting_rules(setting, new_rules.clone())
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
            let sync_editor = sync_editor.clone();
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                main_row,
                #[strong]
                cached_rules,
                async move {
                    let confirmed = form_kit::confirm_destructive(
                        &dialog,
                        &gettext("Clear All Exceptions?"),
                        &gettext(
                            "All always-allow and never-allow user and chat exceptions for this setting will be removed.",
                        ),
                        &gettext("Clear"),
                    )
                    .await;
                    if !confirmed {
                        return;
                    }
                    let Some(client_id) = dialog.client_id() else {
                        return;
                    };
                    let prev_rules = cached_rules.borrow().clone().unwrap_or_default();
                    let (base, _, _) = classify_rules(&prev_rules.rules);
                    let new_rules =
                        build_updated_rules(&prev_rules.rules, base_to_td_rule(base), false);
                    let setting = spec.setting.clone();

                    match model::SettingsDomain::new(client_id)
                        .set_user_privacy_setting_rules(setting, new_rules.clone())
                        .await
                    {
                        Ok(()) => {
                            main_row.set_subtitle(&format_rules_summary(&new_rules.rules));
                            cached_rules.replace(Some(new_rules.clone()));
                            sync_editor(&new_rules);
                            dialog.show_toast(&gettext("Exceptions cleared"));
                        }
                        Err(err) => {
                            dialog.show_error_toast(&gettext("Failed to clear exceptions"), &err);
                        }
                    }
                }
            ));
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
