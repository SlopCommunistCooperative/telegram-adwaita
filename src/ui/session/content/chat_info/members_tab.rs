use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::helpers::member_role_badge;
use super::helpers::sort_chat_members;
use super::media_tab::build_empty_state;
use super::ChatInfoWindow;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

const MEMBERS_PAGE_SIZE: i32 = 50;

#[derive(Debug, Default)]
struct MembersTabState {
    loaded_initial: bool,
    is_loading: bool,
    recent_offset: i32,
    has_more: bool,
    seen_ids: HashSet<i64>,
    basic_group_populated: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct MembersTab {
    root: gtk::Box,
    list_box: gtk::ListBox,
    spinner: gtk::Spinner,
    empty_box: gtk::Box,
    load_more_btn: gtk::Button,
    state: Rc<RefCell<MembersTabState>>,
}

impl MembersTab {
    pub(crate) fn new(
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(8)
            .margin_bottom(16)
            .build();

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .visible(false)
            .build();

        let spinner = gtk::Spinner::builder()
            .halign(gtk::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .visible(false)
            .build();

        let empty_box = build_empty_state(
            "system-users-symbolic",
            &gettext("No Members Available"),
            &gettext("Member list is empty or hidden by group settings."),
        );
        empty_box.set_visible(false);

        let load_more_btn = gtk::Button::builder()
            .label(gettext("Load More"))
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .visible(false)
            .build();

        root.append(&list_box);
        root.append(&spinner);
        root.append(&empty_box);
        root.append(&load_more_btn);

        let tab = Self {
            root,
            list_box,
            spinner,
            empty_box,
            load_more_btn: load_more_btn.clone(),
            state: Rc::new(RefCell::new(MembersTabState::default())),
        };

        let tab_clone = tab.clone();
        let gen_clone = generation.clone();
        load_more_btn.connect_clicked(clone!(
            #[weak]
            window,
            #[weak]
            chat,
            move |_| {
                tab_clone.load_more_supergroup(&window, &chat, &gen_clone);
            }
        ));

        tab
    }

    pub(crate) fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Directly populates the tab from `BasicGroupFullInfo.members` to avoid a duplicate TDLib call.
    pub(crate) fn populate_basic_group_members(
        &self,
        session: &model::ClientStateSession,
        mut members: Vec<tdlib::types::ChatMember>,
        generation: &Rc<Cell<u64>>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            if state.basic_group_populated {
                return;
            }
            state.basic_group_populated = true;
            state.loaded_initial = true;
            state.is_loading = false;
            state.has_more = false;
        }

        sort_chat_members(&mut members);
        let expected_gen = generation.get();
        self.append_members(session, members, generation, expected_gen);
        self.spinner.stop();
        self.spinner.set_visible(false);
        self.load_more_btn.set_visible(false);
    }

    pub(crate) fn ensure_loaded(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) {
        let should_load = {
            let mut state = self.state.borrow_mut();
            if state.loaded_initial {
                false
            } else {
                state.loaded_initial = true;
                true
            }
        };

        if !should_load {
            return;
        }

        match chat.chat_type() {
            model::ChatType::BasicGroup(basic_group) => {
                self.load_basic_group(window, chat, basic_group.id(), generation);
            }
            model::ChatType::Supergroup(supergroup) => {
                self.load_supergroup_initial(window, chat, supergroup.id(), generation);
            }
            _ => {
                self.empty_box.set_visible(true);
            }
        }
    }

    fn load_basic_group(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        basic_group_id: i64,
        generation: &Rc<Cell<u64>>,
    ) {
        let expected_gen = generation.get();
        let session = chat.session_();
        let client_id = session.client_().id();

        self.spinner.set_visible(true);
        self.spinner.start();

        let tab = self.clone();
        let gen_rc = generation.clone();

        utils::spawn(clone!(
            #[weak]
            window,
            #[weak]
            session,
            async move {
                let res =
                    tdlib::functions::get_basic_group_full_info(basic_group_id, client_id).await;
                if gen_rc.get() != expected_gen {
                    return;
                }

                tab.spinner.stop();
                tab.spinner.set_visible(false);

                match res {
                    Ok(tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info)) => {
                        tab.populate_basic_group_members(&session, info.members, &gen_rc);
                    }
                    Err(err) => {
                        log::warn!("Failed to load basic group members: {err:?}");
                        tab.empty_box.set_visible(tab.state.borrow().seen_ids.is_empty());
                        window.show_toast(&gettext("Failed to load group members"));
                    }
                }
            }
        ));
    }

    fn load_supergroup_initial(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        supergroup_id: i64,
        generation: &Rc<Cell<u64>>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            if state.is_loading {
                return;
            }
            state.is_loading = true;
            state.recent_offset = 0;
            state.has_more = true;
        }

        let expected_gen = generation.get();
        let session = chat.session_();
        let client_id = session.client_().id();

        self.spinner.set_visible(true);
        self.spinner.start();
        self.load_more_btn.set_sensitive(false);

        let tab = self.clone();
        let gen_rc = generation.clone();

        utils::spawn(clone!(
            #[weak]
            window,
            #[weak]
            session,
            async move {
                // Load admins first so Owner & Admins appear cleanly at the top,
                // followed by recent members.
                let admins_res = tdlib::functions::get_supergroup_members(
                    supergroup_id,
                    Some(tdlib::enums::SupergroupMembersFilter::Administrators),
                    0,
                    MEMBERS_PAGE_SIZE,
                    client_id,
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                if let Ok(tdlib::enums::ChatMembers::ChatMembers(mut admins)) = admins_res {
                    sort_chat_members(&mut admins.members);
                    tab.append_members(&session, admins.members, &gen_rc, expected_gen);
                }

                let recent_res = tdlib::functions::get_supergroup_members(
                    supergroup_id,
                    Some(tdlib::enums::SupergroupMembersFilter::Recent),
                    0,
                    MEMBERS_PAGE_SIZE,
                    client_id,
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                tab.spinner.stop();
                tab.spinner.set_visible(false);
                tab.load_more_btn.set_sensitive(true);

                match recent_res {
                    Ok(tdlib::enums::ChatMembers::ChatMembers(recent)) => {
                        let count = recent.members.len() as i32;
                        tab.append_members(&session, recent.members, &gen_rc, expected_gen);

                        let (has_more, is_empty) = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.recent_offset = count;
                            state.has_more = count > 0 && state.recent_offset < recent.total_count;
                            (state.has_more, state.seen_ids.is_empty())
                        };

                        tab.load_more_btn.set_visible(has_more);
                        tab.empty_box.set_visible(is_empty);
                    }
                    Err(err) => {
                        log::warn!("Failed to load supergroup members: {err:?}");
                        let is_empty = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.has_more = false;
                            state.seen_ids.is_empty()
                        };
                        tab.empty_box.set_visible(is_empty);
                        if is_empty {
                            window.show_toast(&gettext("Failed to load members"));
                        }
                    }
                }
            }
        ));
    }

    fn load_more_supergroup(
        &self,
        window: &ChatInfoWindow,
        chat: &model::Chat,
        generation: &Rc<Cell<u64>>,
    ) {
        let model::ChatType::Supergroup(supergroup) = chat.chat_type() else {
            return;
        };
        let supergroup_id = supergroup.id();

        let offset = {
            let mut state = self.state.borrow_mut();
            if state.is_loading || !state.has_more {
                return;
            }
            state.is_loading = true;
            state.recent_offset
        };

        let expected_gen = generation.get();
        let session = chat.session_();
        let client_id = session.client_().id();

        self.spinner.set_visible(true);
        self.spinner.start();
        self.load_more_btn.set_sensitive(false);

        let tab = self.clone();
        let gen_rc = generation.clone();

        utils::spawn(clone!(
            #[weak]
            window,
            #[weak]
            session,
            async move {
                let res = tdlib::functions::get_supergroup_members(
                    supergroup_id,
                    Some(tdlib::enums::SupergroupMembersFilter::Recent),
                    offset,
                    MEMBERS_PAGE_SIZE,
                    client_id,
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                tab.spinner.stop();
                tab.spinner.set_visible(false);
                tab.load_more_btn.set_sensitive(true);

                match res {
                    Ok(tdlib::enums::ChatMembers::ChatMembers(page)) => {
                        let count = page.members.len() as i32;
                        tab.append_members(&session, page.members, &gen_rc, expected_gen);

                        let has_more = {
                            let mut state = tab.state.borrow_mut();
                            state.is_loading = false;
                            state.recent_offset += count;
                            state.has_more = count > 0 && state.recent_offset < page.total_count;
                            state.has_more
                        };
                        tab.load_more_btn.set_visible(has_more);
                    }
                    Err(err) => {
                        log::warn!("Failed to load more members: {err:?}");
                        tab.state.borrow_mut().is_loading = false;
                        window.show_toast(&gettext("Failed to load more members"));
                    }
                }
            }
        ));
    }

    fn append_members(
        &self,
        session: &model::ClientStateSession,
        members: Vec<tdlib::types::ChatMember>,
        gen_rc: &Rc<Cell<u64>>,
        expected_gen: u64,
    ) {
        let mut added_any = false;
        for member in members {
            let member_key = match &member.member_id {
                tdlib::enums::MessageSender::User(u) => u.user_id,
                tdlib::enums::MessageSender::Chat(c) => c.chat_id,
            };

            let is_new = self.state.borrow_mut().seen_ids.insert(member_key);
            if !is_new {
                continue;
            }

            let row = build_member_row(session, member, gen_rc, expected_gen);
            self.list_box.append(&row);
            added_any = true;
        }

        if added_any {
            self.list_box.set_visible(true);
            self.empty_box.set_visible(false);
        } else if self.state.borrow().seen_ids.is_empty() {
            self.empty_box.set_visible(true);
        }
    }
}

fn build_member_row(
    session: &model::ClientStateSession,
    member: tdlib::types::ChatMember,
    gen_rc: &Rc<Cell<u64>>,
    expected_gen: u64,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(gettext("Loading…"))
        .activatable(false)
        .build();
    row.set_use_markup(false);

    let avatar = ui::Avatar::new();
    avatar.set_size(40);
    avatar.set_valign(gtk::Align::Center);
    row.add_prefix(&avatar);

    if let Some(badge_text) = member_role_badge(&member.status) {
        let is_privileged = matches!(
            member.status,
            tdlib::enums::ChatMemberStatus::Creator(_)
                | tdlib::enums::ChatMemberStatus::Administrator(_)
        );
        let badge = gtk::Label::builder()
            .label(&badge_text)
            .valign(gtk::Align::Center)
            .css_classes(if is_privileged {
                ["caption", "accent"]
            } else {
                ["caption", "dim-label"]
            })
            .build();
        row.add_suffix(&badge);
    }

    let client_id = session.client_().id();
    let gen_rc = gen_rc.clone();

    match member.member_id {
        tdlib::enums::MessageSender::User(u) => {
            let user_id = u.user_id;
            utils::spawn(clone!(
                #[weak]
                row,
                #[weak]
                avatar,
                #[weak]
                session,
                async move {
                    if let Ok(tdlib::enums::User::User(td_user)) =
                        tdlib::functions::get_user(user_id, client_id).await
                    {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        let is_bot = matches!(td_user.r#type, tdlib::enums::UserType::Bot(_));
                        let user = session.upsert_user(td_user);
                        avatar.set_item(Some(user.clone().upcast::<glib::Object>()));

                        let name = strings::user_display_name(&user, true);
                        row.set_title(&if name.is_empty() {
                            gettext("Deleted Account")
                        } else {
                            name
                        });

                        let status_text = if is_bot {
                            gettext("bot")
                        } else {
                            strings::user_status(&user.status().0)
                        };
                        if !status_text.is_empty() {
                            row.set_subtitle(&status_text);
                        }
                    }
                }
            ));
        }
        tdlib::enums::MessageSender::Chat(c) => {
            if let Some(chat) = session.try_chat(c.chat_id) {
                avatar.set_item(Some(chat.clone().upcast::<glib::Object>()));
                row.set_title(&chat.title());
                return row;
            }
            let chat_id = c.chat_id;
            utils::spawn(clone!(
                #[weak]
                row,
                async move {
                    if let Ok(tdlib::enums::Chat::Chat(td_chat)) =
                        tdlib::functions::get_chat(chat_id, client_id).await
                    {
                        if gen_rc.get() != expected_gen {
                            return;
                        }
                        row.set_title(&td_chat.title);
                    }
                }
            ));
        }
    }

    row
}
