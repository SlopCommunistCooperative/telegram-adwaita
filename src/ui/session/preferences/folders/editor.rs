use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk::glib::clone;

use super::super::form_kit::{self, ManagedGroupRows};
use super::super::PreferencesDialog;
use super::{links, map_folder_icon};
use crate::model;
use crate::ui;
use crate::utils;

const FOLDER_ICONS: &[&str] = &[
    "All", "Unread", "Unmuted", "Bots", "Channels", "Groups", "Private", "Custom", "Setup", "Cat",
    "Crown", "Favorite", "Flower", "Game", "Home", "Love", "Mask", "Party", "Sport", "Study",
    "Trade", "Travel", "Work",
];

pub(super) fn push_folder_editor_subpage(
    dialog: &PreferencesDialog,
    existing: Option<(i32, tdlib::types::ChatFolder)>,
) {
    let is_edit = existing.is_some();
    let folder_id = existing.as_ref().map(|(id, _)| *id);
    let initial = existing.map(|(_, f)| f).unwrap_or_default();

    let page_title = if is_edit {
        gettext("Edit Folder")
    } else {
        gettext("New Folder")
    };

    let page = adw::PreferencesPage::new();

    // General group: Name & Icon
    let general_group = adw::PreferencesGroup::builder()
        .title(gettext("General"))
        .build();

    let name_entry = adw::EntryRow::builder()
        .title(gettext("Folder Name"))
        .text(&initial.name.text.text)
        .build();
    name_entry.connect_changed(|entry| {
        entry.remove_css_class("error");
    });
    general_group.add(&name_entry);

    let mut icon_choices: Vec<String> = FOLDER_ICONS.iter().map(|s| (*s).to_string()).collect();
    let current_icon = initial
        .icon
        .as_ref()
        .map(|i| i.name.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Custom");
    if !icon_choices.iter().any(|s| s == current_icon) {
        icon_choices.push(current_icon.to_string());
    }
    let icon_refs: Vec<&str> = icon_choices.iter().map(String::as_str).collect();
    let icon_model = gtk::StringList::new(&icon_refs);
    let selected_icon_idx = icon_choices
        .iter()
        .position(|s| s == current_icon)
        .unwrap_or(0) as u32;

    let icon_row = adw::ComboRow::builder()
        .title(gettext("Icon"))
        .model(&icon_model)
        .selected(selected_icon_idx)
        .build();
    let icon_preview = gtk::Image::from_icon_name(map_folder_icon(current_icon));
    icon_preview.set_valign(gtk::Align::Center);
    icon_row.add_prefix(&icon_preview);
    let icon_choices_clone = icon_choices.clone();
    icon_row.connect_selected_notify(clone!(
        #[weak]
        icon_preview,
        move |row| {
            let idx = row.selected() as usize;
            if let Some(name) = icon_choices_clone.get(idx) {
                icon_preview.set_icon_name(Some(map_folder_icon(name)));
            }
        }
    ));
    general_group.add(&icon_row);
    page.add(&general_group);

    // Included Chat Types group
    let included_types_group = adw::PreferencesGroup::builder()
        .title(gettext("Included Chat Types"))
        .build();
    let include_contacts = adw::SwitchRow::builder()
        .title(gettext("Contacts"))
        .active(initial.include_contacts)
        .build();
    let include_non_contacts = adw::SwitchRow::builder()
        .title(gettext("Non-Contacts"))
        .active(initial.include_non_contacts)
        .build();
    let include_groups = adw::SwitchRow::builder()
        .title(gettext("Groups"))
        .active(initial.include_groups)
        .build();
    let include_channels = adw::SwitchRow::builder()
        .title(gettext("Channels"))
        .active(initial.include_channels)
        .build();
    let include_bots = adw::SwitchRow::builder()
        .title(gettext("Bots"))
        .active(initial.include_bots)
        .build();
    included_types_group.add(&include_contacts);
    included_types_group.add(&include_non_contacts);
    included_types_group.add(&include_groups);
    included_types_group.add(&include_channels);
    included_types_group.add(&include_bots);
    page.add(&included_types_group);

    // Excluded Chat Types group
    let excluded_types_group = adw::PreferencesGroup::builder()
        .title(gettext("Excluded Chat Types"))
        .build();
    let exclude_muted = adw::SwitchRow::builder()
        .title(gettext("Muted"))
        .active(initial.exclude_muted)
        .build();
    let exclude_read = adw::SwitchRow::builder()
        .title(gettext("Read"))
        .active(initial.exclude_read)
        .build();
    let exclude_archived = adw::SwitchRow::builder()
        .title(gettext("Archived"))
        .active(initial.exclude_archived)
        .build();
    excluded_types_group.add(&exclude_muted);
    excluded_types_group.add(&exclude_read);
    excluded_types_group.add(&exclude_archived);
    page.add(&excluded_types_group);

    // Included & Excluded Specific Chats
    let included_ids = Rc::new(RefCell::new(initial.included_chat_ids.clone()));
    let excluded_ids = Rc::new(RefCell::new(initial.excluded_chat_ids.clone()));

    let included_chats_group = adw::PreferencesGroup::builder()
        .title(gettext("Included Chats"))
        .description(gettext("Always include these specific chats."))
        .build();
    let excluded_chats_group = adw::PreferencesGroup::builder()
        .title(gettext("Excluded Chats"))
        .description(gettext("Never include these specific chats."))
        .build();

    let specific_lists = Rc::new(SpecificChatLists {
        included_group: included_chats_group.downgrade(),
        excluded_group: excluded_chats_group.downgrade(),
        included_rows: ManagedGroupRows::new(),
        excluded_rows: ManagedGroupRows::new(),
        included_ids: included_ids.clone(),
        excluded_ids: excluded_ids.clone(),
    });
    specific_lists.rebuild_all(dialog);

    page.add(&included_chats_group);
    page.add(&excluded_chats_group);

    // Shareable Invite Links group (Edit mode only)
    if let Some(fid) = folder_id {
        let links_group = adw::PreferencesGroup::builder()
            .title(gettext("Shareable Invite Links"))
            .description(gettext(
                "Create invite links to share this folder. Only folders with specific included chats can be shared.",
            ))
            .build();
        let link_name_entry = adw::EntryRow::builder()
            .title(gettext("New Link Name (Optional)"))
            .build();
        links_group.add(&link_name_entry);

        let create_link_row = adw::ActionRow::builder()
            .title(gettext("Create Invite Link"))
            .activatable(true)
            .build();
        create_link_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));

        let links_rows = ManagedGroupRows::new();

        create_link_row.connect_activated(clone!(
            #[weak]
            dialog,
            #[weak]
            links_group,
            #[weak]
            link_name_entry,
            #[strong]
            included_ids,
            #[strong]
            links_rows,
            move |row| {
                let Some(client_id) = dialog.client_id() else {
                    return;
                };
                let link_name = link_name_entry.text().trim().to_string();
                let fallback_ids = included_ids.borrow().clone();
                row.set_sensitive(false);

                utils::spawn(clone!(
                    #[weak]
                    dialog,
                    #[weak]
                    links_group,
                    #[weak]
                    link_name_entry,
                    #[weak]
                    row,
                    #[strong]
                    links_rows,
                    async move {
                        let settings_domain = model::SettingsDomain::new(client_id);
                        let chat_ids =
                            match settings_domain
                                .get_chats_for_chat_folder_invite_link(fid)
                                .await
                            {
                                Ok(chats) if !chats.chat_ids.is_empty() => chats.chat_ids,
                                _ => fallback_ids,
                            };

                        let res = settings_domain
                            .create_chat_folder_invite_link(fid, link_name, chat_ids)
                            .await;
                        row.set_sensitive(true);

                        match res {
                            Ok(link) => {
                                link_name_entry.set_text("");
                                dialog.clipboard().set_text(&link.invite_link);
                                dialog.show_toast(&gettext("Invite link created and copied"));
                                links::load_invite_links(&dialog, &links_group, &links_rows, fid);
                            }
                            Err(err) => {
                                dialog
                                    .show_error_toast(&gettext("Cannot create invite link"), &err);
                            }
                        }
                    }
                ));
            }
        ));
        links_group.add(&create_link_row);

        links::load_invite_links(dialog, &links_group, &links_rows, fid);
        page.add(&links_group);
    }

    // Save button group
    let save_group = adw::PreferencesGroup::new();
    let save_row = adw::PreferencesRow::builder().activatable(false).build();
    let save_btn = gtk::Button::builder()
        .label(gettext("Save Folder"))
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(6)
        .build();

    let original_name = initial.name.clone();
    let original_pinned = initial.pinned_chat_ids.clone();
    let color_id = initial.color_id;
    let is_shareable = initial.is_shareable;

    save_btn.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        name_entry,
        #[weak]
        icon_row,
        #[weak]
        include_contacts,
        #[weak]
        include_non_contacts,
        #[weak]
        include_groups,
        #[weak]
        include_channels,
        #[weak]
        include_bots,
        #[weak]
        exclude_muted,
        #[weak]
        exclude_read,
        #[weak]
        exclude_archived,
        #[strong]
        included_ids,
        #[strong]
        excluded_ids,
        move |btn| {
            let trimmed_name = name_entry.text().replace('\n', " ").trim().to_string();
            if trimmed_name.is_empty() {
                name_entry.add_css_class("error");
                name_entry.grab_focus();
                dialog.show_toast(&gettext("Folder name cannot be empty"));
                return;
            }
            let Some(client_id) = dialog.client_id() else {
                return;
            };

            let folder_name = if trimmed_name == original_name.text.text {
                original_name.clone()
            } else {
                tdlib::types::ChatFolderName {
                    text: tdlib::types::FormattedText {
                        text: trimmed_name,
                        entities: Vec::new(),
                    },
                    animate_custom_emoji: original_name.animate_custom_emoji,
                }
            };

            let selected_icon = icon_choices
                .get(icon_row.selected() as usize)
                .cloned()
                .unwrap_or_else(|| "Custom".to_string());

            let folder = tdlib::types::ChatFolder {
                name: folder_name,
                icon: Some(tdlib::types::ChatFolderIcon {
                    name: selected_icon,
                }),
                color_id,
                is_shareable,
                pinned_chat_ids: original_pinned.clone(),
                included_chat_ids: included_ids.borrow().clone(),
                excluded_chat_ids: excluded_ids.borrow().clone(),
                exclude_muted: exclude_muted.is_active(),
                exclude_read: exclude_read.is_active(),
                exclude_archived: exclude_archived.is_active(),
                include_contacts: include_contacts.is_active(),
                include_non_contacts: include_non_contacts.is_active(),
                include_bots: include_bots.is_active(),
                include_groups: include_groups.is_active(),
                include_channels: include_channels.is_active(),
            };

            btn.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                dialog,
                #[weak]
                btn,
                async move {
                    let settings_domain = model::SettingsDomain::new(client_id);
                    let res = match folder_id {
                        Some(id) => settings_domain.edit_chat_folder(id, folder).await,
                        None => settings_domain.create_chat_folder(folder).await,
                    };
                    match res {
                        Ok(_) => {
                            dialog.show_toast(&if folder_id.is_some() {
                                gettext("Folder saved")
                            } else {
                                gettext("Folder created")
                            });
                            dialog.pop_subpage();
                        }
                        Err(err) => {
                            btn.set_sensitive(true);
                            dialog.show_error_toast(&gettext("Failed to save folder"), &err);
                        }
                    }
                }
            ));
        }
    ));

    save_row.set_child(Some(&save_btn));
    save_group.add(&save_row);
    page.add(&save_group);

    dialog.push_preferences_subpage(&page_title, &page);
}

struct SpecificChatLists {
    included_group: glib::WeakRef<adw::PreferencesGroup>,
    excluded_group: glib::WeakRef<adw::PreferencesGroup>,
    included_rows: ManagedGroupRows,
    excluded_rows: ManagedGroupRows,
    included_ids: Rc<RefCell<Vec<i64>>>,
    excluded_ids: Rc<RefCell<Vec<i64>>>,
}

impl SpecificChatLists {
    fn rebuild_all(self: &Rc<Self>, dialog: &PreferencesDialog) {
        self.rebuild_side(dialog, true);
        self.rebuild_side(dialog, false);
    }

    fn rebuild_side(self: &Rc<Self>, dialog: &PreferencesDialog, is_included: bool) {
        let (group_ref, rows, target_ids, opposite_ids) = if is_included {
            (
                &self.included_group,
                &self.included_rows,
                &self.included_ids,
                &self.excluded_ids,
            )
        } else {
            (
                &self.excluded_group,
                &self.excluded_rows,
                &self.excluded_ids,
                &self.included_ids,
            )
        };

        let Some(group) = group_ref.upgrade() else {
            return;
        };

        rows.clear(&group);

        let Some(session) = dialog.session_model() else {
            return;
        };
        let client_id = dialog.client_id();

        let ids_snapshot = target_ids.borrow().clone();
        for chat_id in ids_snapshot {
            let title = form_kit::cached_chat_title(Some(&session), chat_id);

            let row = adw::ActionRow::builder()
                .title(&title)
                .use_markup(false)
                .build();

            let avatar = form_kit::make_chat_avatar(&session, chat_id, &title);
            row.add_prefix(&avatar);

            if let Some(cid) = client_id {
                form_kit::resolve_chat_row_and_avatar(&session, cid, chat_id, &row, &avatar);
            }

            let remove_btn = gtk::Button::builder()
                .icon_name("list-remove-symbolic")
                .tooltip_text(gettext("Remove Chat"))
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .build();
            let this = self.clone();
            remove_btn.connect_clicked(clone!(
                #[weak]
                dialog,
                #[strong]
                target_ids,
                move |_| {
                    target_ids.borrow_mut().retain(|&id| id != chat_id);
                    this.rebuild_side(&dialog, is_included);
                }
            ));
            row.add_suffix(&remove_btn);
            rows.add(&group, &row);
        }

        let add_row = adw::ActionRow::builder()
            .title(gettext("Add Chat…"))
            .activatable(true)
            .build();
        add_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        add_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let this = self.clone();
        let target_ids_clone = target_ids.clone();
        let opposite_ids_clone = opposite_ids.clone();
        add_row.connect_activated(clone!(
            #[weak]
            dialog,
            move |_| {
                let picker_title = if is_included {
                    gettext("Include Chats")
                } else {
                    gettext("Exclude Chats")
                };
                let this_inner = this.clone();
                push_chat_picker_subpage(
                    &dialog,
                    &picker_title,
                    &target_ids_clone,
                    &opposite_ids_clone,
                    clone!(
                        #[weak]
                        dialog,
                        move || {
                            this_inner.rebuild_all(&dialog);
                        }
                    ),
                );
            }
        ));
        rows.add(&group, &add_row);
    }
}

fn collect_all_chats(session: &model::ClientStateSession) -> Vec<model::Chat> {
    let mut chats = Vec::new();
    let mut seen = HashSet::new();

    for chat_list in [session.main_chat_list(), session.archive_chat_list()] {
        for idx in 0..chat_list.n_items() {
            let Some(item) = chat_list.item(idx) else {
                continue;
            };
            let Ok(list_item) = item.downcast::<model::ChatListItem>() else {
                continue;
            };
            let Some(chat) = list_item.chat() else {
                continue;
            };
            if seen.insert(chat.id()) {
                chats.push(chat);
            }
        }
    }

    chats
}

fn push_chat_picker_subpage<F: Fn() + 'static>(
    dialog: &PreferencesDialog,
    title: &str,
    target_ids: &Rc<RefCell<Vec<i64>>>,
    opposite_ids: &Rc<RefCell<Vec<i64>>>,
    on_changed: F,
) {
    let Some(session) = dialog.session_model() else {
        return;
    };

    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();

    let search_clamp = adw::Clamp::builder()
        .maximum_size(600)
        .margin_top(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search chats…"))
        .build();
    search_clamp.set_child(Some(&search_entry));
    container.append(&search_clamp);

    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_bottom(18)
        .margin_start(12)
        .margin_end(12)
        .build();

    let clamp = adw::Clamp::builder().maximum_size(600).build();
    clamp.set_child(Some(&list_box));

    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    container.append(&scrolled);

    let on_changed = Rc::new(on_changed);
    let rows_meta: Rc<RefCell<Vec<(adw::ActionRow, String)>>> = Rc::new(RefCell::new(Vec::new()));

    let chats = collect_all_chats(&session);
    if chats.is_empty() {
        let empty_row = adw::ActionRow::builder()
            .title(gettext("No chats loaded"))
            .sensitive(false)
            .build();
        list_box.append(&empty_row);
    } else {
        for chat in chats {
            let chat_id = chat.id();
            let chat_title = chat.title();
            let row = adw::ActionRow::builder()
                .title(&chat_title)
                .use_markup(false)
                .activatable(true)
                .build();

            let avatar = ui::Avatar::new();
            avatar.set_size(32);
            avatar.set_valign(gtk::Align::Center);
            avatar.set_item(Some(chat.upcast()));
            row.add_prefix(&avatar);

            let check = gtk::CheckButton::builder()
                .active(target_ids.borrow().contains(&chat_id))
                .valign(gtk::Align::Center)
                .build();

            check.connect_toggled(clone!(
                #[strong]
                target_ids,
                #[strong]
                opposite_ids,
                #[strong]
                on_changed,
                move |cb| {
                    let mut target = target_ids.borrow_mut();
                    if cb.is_active() {
                        if !target.contains(&chat_id) {
                            target.push(chat_id);
                        }
                        opposite_ids.borrow_mut().retain(|&id| id != chat_id);
                    } else {
                        target.retain(|&id| id != chat_id);
                    }
                    drop(target);
                    on_changed();
                }
            ));

            row.add_suffix(&check);
            row.set_activatable_widget(Some(&check));
            list_box.append(&row);
            rows_meta
                .borrow_mut()
                .push((row, chat_title.to_lowercase()));
        }
    }

    search_entry.connect_search_changed(clone!(
        #[strong]
        rows_meta,
        move |entry| {
            let query = entry.text().trim().to_lowercase();
            for (row, title_lower) in rows_meta.borrow().iter() {
                row.set_visible(query.is_empty() || title_lower.contains(&query));
            }
        }
    ));

    dialog.push_widget_subpage(title, &container);
}
