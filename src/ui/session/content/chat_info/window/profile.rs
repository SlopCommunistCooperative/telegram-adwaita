use gettextrs::gettext;
use glib::clone;
use glib::closure;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::super::helpers::{
    copyable_link_for_chat, format_birthdate, format_slow_mode_delay, split_usernames,
};
use super::ChatInfoWindow;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::utils;

impl ChatInfoWindow {
    pub(super) fn setup_user_profile(&self, chat: &model::Chat, user: &model::User) {
        let imp = self.imp();
        let subtitle_label = imp.subtitle_label.get().unwrap();

        if let tdlib::enums::UserType::Bot(_) = user.user_type().0 {
            subtitle_label.set_label(&gettext("bot"));
        } else {
            model::User::this_expression("status")
                .chain_closure::<String>(closure!(
                    |_: glib::Object, status: model::BoxedUserStatus| {
                        strings::user_status(&status.0)
                    }
                ))
                .bind(subtitle_label, "label", Some(user));
        }

        let initial_username = user.username();
        let initial_phone = user.phone_number();
        self.render_user_details(
            None,
            &initial_username,
            &initial_phone,
            None,
            None,
            0,
        );

        let user_id = user.id();
        let chat_info = model::ChatInfoDomain::from_session(&chat.session_());
        let expected_gen = imp.load_generation.get();
        let gen_rc = imp.load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let (user_res, full_res) = futures::future::join(
                    chat_info.get_user(user_id),
                    chat_info.get_user_full_info(user_id),
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                let td_user = match user_res {
                    Ok(u) => Some(u),
                    Err(e) => {
                        log::warn!("Failed to get user {user_id}: {e:?}");
                        None
                    }
                };

                if let Some(ref u) = td_user {
                    obj.update_badges(u.verification_status.as_ref(), u.is_premium);
                }

                let full_info = match full_res {
                    Ok(info) => Some(info),
                    Err(e) => {
                        log::warn!("Failed to get user full info {user_id}: {e:?}");
                        None
                    }
                };

                if let Some(ref info) = full_info {
                    let blocked = matches!(info.block_list, Some(tdlib::enums::BlockList::Main));
                    obj.imp().is_blocked_override.set(Some(blocked));
                    obj.update_block_button(&chat);
                }

                let usernames_ref = td_user.as_ref().and_then(|u| u.usernames.as_ref());
                let phone = td_user
                    .as_ref()
                    .map(|u| u.phone_number.as_str())
                    .unwrap_or(&initial_phone);
                let bio = full_info
                    .as_ref()
                    .and_then(|i| i.bio.as_ref())
                    .map(|b| b.text.as_str())
                    .filter(|s| !s.trim().is_empty());
                let birthdate = full_info.as_ref().and_then(|i| i.birthdate.as_ref());
                let common_groups = full_info
                    .as_ref()
                    .map(|i| i.group_in_common_count)
                    .unwrap_or(0);

                obj.render_user_details(
                    usernames_ref,
                    &initial_username,
                    phone,
                    bio,
                    birthdate,
                    common_groups,
                );
            }
        ));
    }

    fn render_user_details(
        &self,
        usernames: Option<&tdlib::types::Usernames>,
        fallback_username: &str,
        phone_number: &str,
        bio: Option<&str>,
        birthdate: Option<&tdlib::types::Birthdate>,
        common_groups_count: i32,
    ) {
        self.clear_detail_rows();

        if let Some(bio_text) = bio {
            self.add_detail_row(&gettext("Bio"), bio_text, true);
        }

        let (primary_username, extra_usernames) = split_usernames(usernames, fallback_username);
        self.set_copyable_link(
            copyable_link_for_chat(true, primary_username.as_deref(), None),
            true,
        );

        if let Some(ref primary) = primary_username {
            self.add_detail_row(&gettext("Username"), &format!("@{primary}"), true);
        }

        if !extra_usernames.is_empty() {
            let formatted = extra_usernames
                .iter()
                .map(|u| format!("@{u}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.add_detail_row(&gettext("Also known as"), &formatted, true);
        }

        if !phone_number.trim().is_empty() {
            let formatted_phone = if phone_number.starts_with('+') {
                phone_number.to_string()
            } else {
                format!("+{phone_number}")
            };
            self.add_detail_row(&gettext("Mobile"), &formatted_phone, true);
        }

        if let Some(bd) = birthdate.and_then(format_birthdate) {
            self.add_detail_row(&gettext("Date of Birth"), &bd, false);
        }

        if common_groups_count > 0 {
            let text = ngettext_f(
                "{num} group in common",
                "{num} groups in common",
                common_groups_count as u32,
                &[("num", &common_groups_count.to_string())],
            );
            self.add_detail_row(&gettext("Groups in Common"), &text, false);
        }
    }

    pub(super) fn setup_basic_group_profile(
        &self,
        chat: &model::Chat,
        basic_group: &model::BasicGroup,
    ) {
        let imp = self.imp();
        let subtitle_label = imp.subtitle_label.get().unwrap();

        model::BasicGroup::this_expression("member-count")
            .chain_closure::<String>(closure!(|_: glib::Object, member_count: i32| {
                ngettext_f(
                    "{num} member",
                    "{num} members",
                    member_count.max(0) as u32,
                    &[("num", &member_count.max(0).to_string())],
                )
            }))
            .bind(subtitle_label, "label", Some(basic_group));

        let basic_group_id = basic_group.id();
        let session = chat.session_();
        let chat_info = model::ChatInfoDomain::from_session(&session);
        let expected_gen = imp.load_generation.get();
        let gen_rc = imp.load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                match chat_info.get_basic_group_full_info(basic_group_id).await {
                    Ok(info) => {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        obj.clear_detail_rows();
                        if !info.description.trim().is_empty() {
                            obj.add_detail_row(&gettext("Description"), &info.description, true);
                        }
                        let invite = info
                            .invite_link
                            .as_ref()
                            .map(|l| l.invite_link.as_str())
                            .filter(|s| !s.is_empty());
                        if let Some(link) = invite {
                            obj.add_detail_row(&gettext("Invite Link"), link, true);
                            obj.set_copyable_link(Some(link.to_string()), false);
                        }

                        if !info.members.is_empty() {
                            let count_text = ngettext_f(
                                "{num} member",
                                "{num} members",
                                info.members.len() as u32,
                                &[("num", &info.members.len().to_string())],
                            );
                            obj.add_detail_row(&gettext("Members"), &count_text, false);
                        }

                        if let Some(members_tab) = obj.imp().members_tab.get() {
                            members_tab.populate_basic_group_members(
                                &session,
                                info.members,
                                &gen_rc,
                            );
                        }
                    }
                    Err(err) => {
                        log::warn!("Failed to get basic group full info: {err:?}");
                    }
                }
            }
        ));
    }

    pub(super) fn setup_supergroup_profile(
        &self,
        chat: &model::Chat,
        supergroup: &model::Supergroup,
    ) {
        let imp = self.imp();
        let subtitle_label = imp.subtitle_label.get().unwrap();
        let is_channel = supergroup.is_channel();

        model::Supergroup::this_expression("member-count")
            .chain_closure::<String>(closure!(move |_: glib::Object, member_count: i32| {
                let count = member_count.max(0);
                if is_channel {
                    ngettext_f(
                        "{num} subscriber",
                        "{num} subscribers",
                        count as u32,
                        &[("num", &count.to_string())],
                    )
                } else {
                    ngettext_f(
                        "{num} member",
                        "{num} members",
                        count as u32,
                        &[("num", &count.to_string())],
                    )
                }
            }))
            .bind(subtitle_label, "label", Some(supergroup));

        let initial_username = supergroup.username();
        self.render_supergroup_details(
            is_channel,
            None,
            &initial_username,
            None,
            None,
            supergroup.member_count(),
            0,
            0,
            None,
        );

        let supergroup_id = supergroup.id();
        let session = chat.session_();
        let chat_info = model::ChatInfoDomain::from_session(&session);
        let expected_gen = imp.load_generation.get();
        let gen_rc = imp.load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            #[weak]
            session,
            async move {
                let (sg_res, full_res) = futures::future::join(
                    chat_info.get_supergroup(supergroup_id),
                    chat_info.get_supergroup_full_info(supergroup_id),
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                let td_sg = match sg_res {
                    Ok(sg) => Some(sg),
                    Err(e) => {
                        log::warn!("Failed to get supergroup {supergroup_id}: {e:?}");
                        None
                    }
                };

                if let Some(ref sg) = td_sg {
                    obj.update_badges(sg.verification_status.as_ref(), false);
                }

                let full_info = match full_res {
                    Ok(info) => Some(info),
                    Err(e) => {
                        log::warn!("Failed to get supergroup full info {supergroup_id}: {e:?}");
                        None
                    }
                };

                // Update Members tab visibility based on broadcast/channel & can_get_members
                let is_broadcast = td_sg
                    .as_ref()
                    .map(|sg| sg.is_channel || sg.is_broadcast_group)
                    .unwrap_or(is_channel);
                let can_get_members = full_info
                    .as_ref()
                    .map(|info| info.can_get_members)
                    .unwrap_or(!is_broadcast);
                let show_members_tab = !is_broadcast || can_get_members;

                if let Some(page) = obj.imp().members_page.get() {
                    page.set_visible(show_members_tab);
                    if !show_members_tab {
                        if let Some(stack) = obj.imp().view_stack.get() {
                            if stack.visible_child_name().as_deref() == Some("members") {
                                stack.set_visible_child_name("media");
                            }
                        }
                    } else if let Some(stack) = obj.imp().view_stack.get() {
                        if stack.visible_child_name().as_deref() == Some("members") {
                            obj.load_tab_by_name("members", &chat);
                        }
                    }
                }

                // Resolve linked chat title if present
                let linked_chat_title = if let Some(linked_id) = full_info
                    .as_ref()
                    .map(|i| i.linked_chat_id)
                    .filter(|&id| id != 0)
                {
                    if let Some(cached) = session.try_chat(linked_id) {
                        Some(cached.title())
                    } else if let Ok(td_linked) = chat_info.get_chat(linked_id).await {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        Some(td_linked.title)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let usernames_ref = td_sg.as_ref().and_then(|sg| sg.usernames.as_ref());
                let description = full_info
                    .as_ref()
                    .map(|i| i.description.as_str())
                    .filter(|s| !s.trim().is_empty());
                let invite_link = full_info
                    .as_ref()
                    .and_then(|i| i.invite_link.as_ref())
                    .map(|l| l.invite_link.as_str())
                    .filter(|s| !s.is_empty());
                let member_count = full_info
                    .as_ref()
                    .map(|i| i.member_count)
                    .filter(|&c| c > 0)
                    .or_else(|| td_sg.as_ref().map(|sg| sg.member_count))
                    .unwrap_or(0);
                let admin_count = full_info.as_ref().map(|i| i.administrator_count).unwrap_or(0);
                let slow_mode = full_info.as_ref().map(|i| i.slow_mode_delay).unwrap_or(0);

                obj.render_supergroup_details(
                    is_channel,
                    usernames_ref,
                    &initial_username,
                    description,
                    invite_link,
                    member_count,
                    admin_count,
                    slow_mode,
                    linked_chat_title.as_deref(),
                );
            }
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn render_supergroup_details(
        &self,
        is_channel: bool,
        usernames: Option<&tdlib::types::Usernames>,
        fallback_username: &str,
        description: Option<&str>,
        invite_link: Option<&str>,
        member_count: i32,
        admin_count: i32,
        slow_mode_delay: i32,
        linked_chat_title: Option<&str>,
    ) {
        self.clear_detail_rows();

        if let Some(desc) = description {
            self.add_detail_row(&gettext("Description"), desc, true);
        }

        let (primary_username, extra_usernames) = split_usernames(usernames, fallback_username);
        self.set_copyable_link(
            copyable_link_for_chat(false, primary_username.as_deref(), invite_link),
            false,
        );

        if let Some(ref primary) = primary_username {
            self.add_detail_row(&gettext("Link"), &format!("https://t.me/{primary}"), true);
        }

        if !extra_usernames.is_empty() {
            let formatted = extra_usernames
                .iter()
                .map(|u| format!("@{u}"))
                .collect::<Vec<_>>()
                .join(", ");
            self.add_detail_row(&gettext("Additional Usernames"), &formatted, true);
        }

        if let Some(link) = invite_link {
            self.add_detail_row(&gettext("Invite Link"), link, true);
        }

        if member_count > 0 {
            let base = if is_channel {
                ngettext_f(
                    "{num} subscriber",
                    "{num} subscribers",
                    member_count as u32,
                    &[("num", &member_count.to_string())],
                )
            } else {
                ngettext_f(
                    "{num} member",
                    "{num} members",
                    member_count as u32,
                    &[("num", &member_count.to_string())],
                )
            };
            let full = if admin_count > 0 {
                let admins = ngettext_f(
                    "{num} admin",
                    "{num} admins",
                    admin_count as u32,
                    &[("num", &admin_count.to_string())],
                );
                format!("{base} · {admins}")
            } else {
                base
            };
            let title = if is_channel {
                gettext("Subscribers")
            } else {
                gettext("Members")
            };
            self.add_detail_row(&title, &full, false);
        }

        if slow_mode_delay > 0 {
            let formatted = format_slow_mode_delay(slow_mode_delay);
            self.add_detail_row(
                &gettext("Slow Mode"),
                &format!("{} {}", gettext("1 message every"), formatted),
                false,
            );
        }

        if let Some(linked_title) = linked_chat_title.filter(|s| !s.trim().is_empty()) {
            let title = if is_channel {
                gettext("Discussion Group")
            } else {
                gettext("Linked Channel")
            };
            self.add_detail_row(&title, linked_title, false);
        }
    }
}
