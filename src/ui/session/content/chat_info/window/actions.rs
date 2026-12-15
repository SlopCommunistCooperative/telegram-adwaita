use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::super::helpers::is_chat_muted;
use super::{pill_button_content, ChatInfoWindow};
use crate::model;
use crate::strings;
use crate::utils;

impl ChatInfoWindow {
    fn scope_default_mute_for(&self, chat: &model::Chat) -> i32 {
        let session = chat.session_();
        match chat.chat_type() {
            model::ChatType::Private(_) | model::ChatType::Secret(_) => {
                session.private_chats_notification_settings().0.mute_for
            }
            model::ChatType::BasicGroup(_) => {
                session.group_chats_notification_settings().0.mute_for
            }
            model::ChatType::Supergroup(sg) => {
                if sg.is_channel() {
                    session.channel_chats_notification_settings().0.mute_for
                } else {
                    session.group_chats_notification_settings().0.mute_for
                }
            }
        }
    }

    pub(super) fn update_mute_button(&self, chat: &model::Chat) {
        let Some(btn) = self.imp().mute_button.get() else {
            return;
        };
        let settings = chat.notification_settings().0;
        let muted = is_chat_muted(&settings, self.scope_default_mute_for(chat));

        if muted {
            btn.set_child(Some(&pill_button_content(
                "audio-volume-high-symbolic",
                &gettext("Unmute"),
            )));
            btn.set_tooltip_text(Some(&gettext("Unmute notifications for this chat")));
        } else {
            btn.set_child(Some(&pill_button_content(
                "audio-volume-muted-symbolic",
                &gettext("Mute"),
            )));
            btn.set_tooltip_text(Some(&gettext("Mute notifications for this chat")));
        }
    }

    pub(super) fn toggle_mute(&self, chat: &model::Chat) {
        let mut settings = chat.notification_settings().0;
        let default_mute_for = self.scope_default_mute_for(chat);
        let currently_muted = is_chat_muted(&settings, default_mute_for);

        settings.use_default_mute_for = false;
        if currently_muted {
            settings.mute_for = 0;
        } else {
            let now = glib::DateTime::now_utc()
                .map(|dt| dt.to_unix() as i32)
                .unwrap_or(0);
            settings.mute_for = (i32::MAX - now).max(365 * 24 * 3600);
        }

        let chat_id = chat.id();
        let chat_info = model::ChatInfoDomain::from_session(&chat.session_());
        let expected_gen = self.imp().load_generation.get();
        let gen_rc = self.imp().load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match chat_info.set_chat_notification_settings(chat_id, settings).await {
                    Ok(()) => {
                        if gen_rc.get() == expected_gen {
                            let msg = if currently_muted {
                                gettext("Notifications unmuted")
                            } else {
                                gettext("Notifications muted")
                            };
                            obj.show_toast(&msg);
                        }
                    }
                    Err(err) => {
                        log::warn!("Failed to toggle chat mute: {err:?}");
                        if gen_rc.get() == expected_gen {
                            obj.show_toast(&gettext("Failed to update notification settings"));
                        }
                    }
                }
            }
        ));
    }

    pub(super) fn setup_danger_button(&self, chat: &model::Chat, btn: &gtk::Button) {
        match chat.chat_type() {
            model::ChatType::Private(user) => {
                // Do not show Block on Saved Messages (self chat)
                if user.id() == chat.session_().me_().id() {
                    btn.set_visible(false);
                    return;
                }
                self.update_block_button(chat);
                chat.connect_notify_local(
                    Some("block-list"),
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |chat, _| {
                            obj.imp().is_blocked_override.set(None);
                            obj.update_block_button(chat);
                        }
                    ),
                );
                btn.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    chat,
                    move |_| {
                        obj.on_block_or_unblock_clicked(&chat);
                    }
                ));
            }
            model::ChatType::BasicGroup(bg) => {
                let is_member = !matches!(
                    bg.status().0,
                    tdlib::enums::ChatMemberStatus::Left | tdlib::enums::ChatMemberStatus::Banned(_)
                );
                if is_member {
                    btn.set_child(Some(&pill_button_content(
                        "application-exit-symbolic",
                        &gettext("Leave"),
                    )));
                    btn.add_css_class("destructive-action");
                    btn.set_visible(true);
                    btn.connect_clicked(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        chat,
                        move |_| {
                            obj.confirm_and_leave_chat(&chat, false);
                        }
                    ));
                }
            }
            model::ChatType::Supergroup(sg) => {
                let is_channel = sg.is_channel();
                let is_member = !matches!(
                    sg.status().0,
                    tdlib::enums::ChatMemberStatus::Left | tdlib::enums::ChatMemberStatus::Banned(_)
                );
                if is_member {
                    btn.set_child(Some(&pill_button_content(
                        "application-exit-symbolic",
                        &gettext("Leave"),
                    )));
                    btn.add_css_class("destructive-action");
                    btn.set_visible(true);
                    btn.connect_clicked(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        chat,
                        move |_| {
                            obj.confirm_and_leave_chat(&chat, is_channel);
                        }
                    ));
                }
            }
            model::ChatType::Secret(_) => {
                btn.set_visible(false);
            }
        }
    }

    fn is_user_blocked(&self, chat: &model::Chat) -> bool {
        if let Some(override_val) = self.imp().is_blocked_override.get() {
            return override_val;
        }
        matches!(
            chat.block_list().map(|b| b.0),
            Some(tdlib::enums::BlockList::Main)
        )
    }

    pub(super) fn update_block_button(&self, chat: &model::Chat) {
        let Some(btn) = self.imp().danger_button.get() else {
            return;
        };
        let blocked = self.is_user_blocked(chat);
        btn.set_visible(true);
        if blocked {
            btn.remove_css_class("destructive-action");
            btn.set_child(Some(&pill_button_content(
                "tg-circle-check-filled-symbolic",
                &gettext("Unblock"),
            )));
            btn.set_tooltip_text(Some(&gettext("Unblock this user")));
        } else {
            btn.add_css_class("destructive-action");
            btn.set_child(Some(&pill_button_content(
                "action-unavailable-symbolic",
                &gettext("Block"),
            )));
            btn.set_tooltip_text(Some(&gettext("Block this user")));
        }
    }

    fn on_block_or_unblock_clicked(&self, chat: &model::Chat) {
        let model::ChatType::Private(user) = chat.chat_type() else {
            return;
        };
        let user_id = user.id();
        let display_name = strings::user_display_name(&user, true);
        let client_id = chat.session_().client_().id();
        let currently_blocked = self.is_user_blocked(chat);
        let expected_gen = self.imp().load_generation.get();
        let gen_rc = self.imp().load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                if !currently_blocked {
                    let alert = adw::AlertDialog::builder()
                        .heading(gettext("Block User?"))
                        .body(format!(
                            "{} {}",
                            display_name,
                            gettext("will not be able to message or call you.")
                        ))
                        .build();
                    alert.add_responses(&[
                        ("cancel", &gettext("_Cancel")),
                        ("block", &gettext("_Block")),
                    ]);
                    alert.set_default_response(Some("cancel"));
                    alert.set_close_response("cancel");
                    alert.set_response_appearance("block", adw::ResponseAppearance::Destructive);

                    if alert.choose_future(Some(&obj)).await != "block" {
                        return;
                    }
                }

                if gen_rc.get() != expected_gen {
                    return;
                }

                let sender = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                    user_id,
                });
                let block_list = if currently_blocked {
                    None
                } else {
                    Some(tdlib::enums::BlockList::Main)
                };

                let chat_info = model::ChatInfoDomain::new(client_id);
                match chat_info.set_message_sender_block_list(sender, block_list).await {
                    Ok(()) => {
                        if gen_rc.get() == expected_gen {
                            obj.imp().is_blocked_override.set(Some(!currently_blocked));
                            obj.update_block_button(&chat);
                            let msg = if currently_blocked {
                                gettext("User unblocked")
                            } else {
                                gettext("User blocked")
                            };
                            obj.show_toast(&msg);
                        }
                    }
                    Err(err) => {
                        log::warn!("Failed to change block status: {err:?}");
                        if gen_rc.get() == expected_gen {
                            obj.show_toast(&gettext("Failed to update block status"));
                        }
                    }
                }
            }
        ));
    }

    fn confirm_and_leave_chat(&self, chat: &model::Chat, is_channel: bool) {
        let chat_id = chat.id();
        let chat_title = chat.title();
        let chat_info = model::ChatInfoDomain::from_session(&chat.session_());
        let expected_gen = self.imp().load_generation.get();
        let gen_rc = self.imp().load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let heading = if is_channel {
                    gettext("Leave Channel?")
                } else {
                    gettext("Leave Group?")
                };
                let body = if is_channel {
                    format!("{} \"{}\"?", gettext("Do you want to leave"), chat_title)
                } else {
                    format!(
                        "{} \"{}\"?",
                        gettext("Do you want to leave the group"),
                        chat_title
                    )
                };

                let alert = adw::AlertDialog::builder()
                    .heading(heading)
                    .body(body)
                    .build();
                alert.add_responses(&[
                    ("cancel", &gettext("_Cancel")),
                    ("leave", &gettext("_Leave")),
                ]);
                alert.set_default_response(Some("cancel"));
                alert.set_close_response("cancel");
                alert.set_response_appearance("leave", adw::ResponseAppearance::Destructive);

                if alert.choose_future(Some(&obj)).await != "leave" {
                    return;
                }

                if gen_rc.get() != expected_gen {
                    return;
                }

                match chat_info.leave_chat(chat_id).await {
                    Ok(()) => {
                        obj.close();
                    }
                    Err(err) => {
                        log::warn!("Failed to leave chat {chat_id}: {err:?}");
                        if gen_rc.get() == expected_gen {
                            obj.show_toast(&gettext("Failed to leave chat"));
                        }
                    }
                }
            }
        ));
    }
}
