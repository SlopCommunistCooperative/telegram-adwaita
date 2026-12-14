#[path = "chat_info/mod.rs"]
mod chat_info;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::closure;
use gtk::gdk;
use gtk::glib;

use self::chat_info::helpers::copyable_link_for_chat;
use self::chat_info::helpers::format_birthdate;
use self::chat_info::helpers::format_slow_mode_delay;
use self::chat_info::helpers::is_chat_muted;
use self::chat_info::helpers::split_usernames;
use self::chat_info::list_tabs::SharedListKind;
use self::chat_info::list_tabs::SharedListTab;
use self::chat_info::media_tab::MediaTab;
use self::chat_info::members_tab::MembersTab;
use crate::expressions;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct ChatInfoWindow {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) load_generation: Rc<Cell<u64>>,
        pub(super) toast_overlay: OnceCell<adw::ToastOverlay>,
        pub(super) badges_box: OnceCell<gtk::Box>,
        pub(super) subtitle_label: OnceCell<gtk::Label>,
        pub(super) details_group: OnceCell<adw::PreferencesGroup>,
        pub(super) detail_rows: RefCell<Vec<adw::ActionRow>>,
        pub(super) mute_button: OnceCell<gtk::Button>,
        pub(super) copy_link_button: OnceCell<gtk::Button>,
        pub(super) copyable_link: RefCell<Option<String>>,
        pub(super) danger_button: OnceCell<gtk::Button>,
        pub(super) is_blocked_override: Cell<Option<bool>>,
        pub(super) view_stack: OnceCell<adw::ViewStack>,
        pub(super) members_page: OnceCell<adw::ViewStackPage>,
        pub(super) members_tab: OnceCell<MembersTab>,
        pub(super) media_tab: OnceCell<MediaTab>,
        pub(super) files_tab: OnceCell<SharedListTab>,
        pub(super) links_tab: OnceCell<SharedListTab>,
        pub(super) audio_tab: OnceCell<SharedListTab>,
        pub(super) voice_tab: OnceCell<SharedListTab>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatInfoWindow {
        const NAME: &'static str = "PaplChatInfoWindow";
        type Type = super::ChatInfoWindow;
        type ParentType = adw::Window;
    }

    impl ObjectImpl for ChatInfoWindow {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .construct_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.chat.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_window();
        }

        fn dispose(&self) {
            // Invalidate any in-flight async tasks so they never mutate disposed widgets.
            self.load_generation
                .set(self.load_generation.get().wrapping_add(1));
        }
    }

    impl WidgetImpl for ChatInfoWindow {}
    impl WindowImpl for ChatInfoWindow {
        fn close_request(&self) -> glib::Propagation {
            self.load_generation
                .set(self.load_generation.get().wrapping_add(1));
            self.parent_close_request()
        }
    }
    impl AdwWindowImpl for ChatInfoWindow {}
}

glib::wrapper! {
    pub(crate) struct ChatInfoWindow(ObjectSubclass<imp::ChatInfoWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl ChatInfoWindow {
    pub(crate) fn new(parent_window: &Option<gtk::Window>, chat: &model::Chat) -> Self {
        glib::Object::builder()
            .property("transient-for", parent_window)
            .property("chat", chat)
            .build()
    }

    pub(crate) fn chat(&self) -> Option<&model::Chat> {
        self.imp().chat.get()
    }

    pub(crate) fn show_toast(&self, message: &str) {
        if let Some(overlay) = self.imp().toast_overlay.get() {
            overlay.add_toast(adw::Toast::new(message));
        }
    }

    fn setup_window(&self) {
        let Some(chat) = self.chat().cloned() else {
            return;
        };

        self.add_css_class("chat-info");
        self.set_default_width(540);
        self.set_default_height(720);
        self.set_modal(true);

        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifier| {
                if key == gdk::Key::Escape
                    || (key == gdk::Key::w && modifier == gdk::ModifierType::CONTROL_MASK)
                {
                    obj.close();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.add_controller(key_controller);

        let window_title_text = match chat.chat_type() {
            model::ChatType::Private(_) | model::ChatType::Secret(_) => gettext("Profile"),
            model::ChatType::BasicGroup(_) => gettext("Group Info"),
            model::ChatType::Supergroup(sg) => {
                if sg.is_channel() {
                    gettext("Channel Info")
                } else {
                    gettext("Group Info")
                }
            }
        };
        self.set_title(Some(&window_title_text));

        let header_bar = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new(&window_title_text, ""))
            .build();

        let main_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(16)
            .margin_top(16)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .build();

        // 1. Profile Header
        main_box.append(&self.build_profile_header(&chat));

        // 2. Details PreferencesGroup
        let details_group = adw::PreferencesGroup::builder()
            .title(gettext("Info"))
            .visible(false)
            .build();
        self.imp().details_group.set(details_group.clone()).unwrap();
        main_box.append(&details_group);

        // 3. Shared Media & Members Tabs
        main_box.append(&self.build_tabs_section(&chat));

        let clamp = adw::Clamp::builder()
            .maximum_size(560)
            .tightening_threshold(440)
            .child(&main_box)
            .build();

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&clamp)
            .build();

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header_bar);
        toolbar_view.set_content(Some(&scrolled));

        let toast_overlay = adw::ToastOverlay::new();
        toast_overlay.set_child(Some(&toolbar_view));
        self.imp().toast_overlay.set(toast_overlay.clone()).unwrap();
        self.set_content(Some(&toast_overlay));

        // Populate chat-type-specific header bindings, quick actions, and async full info
        match chat.chat_type() {
            model::ChatType::Private(user) => {
                self.setup_user_profile(&chat, &user);
            }
            model::ChatType::Secret(secret) => {
                self.setup_user_profile(&chat, &secret.user_());
            }
            model::ChatType::BasicGroup(basic_group) => {
                self.setup_basic_group_profile(&chat, &basic_group);
            }
            model::ChatType::Supergroup(supergroup) => {
                self.setup_supergroup_profile(&chat, &supergroup);
            }
        }

        // Trigger initial load ONLY for the currently active tab (lazy-load all others!)
        if let Some(stack) = self.imp().view_stack.get() {
            if let Some(name) = stack.visible_child_name() {
                self.load_tab_by_name(&name, &chat);
            }
        }
    }

    fn build_profile_header(&self, chat: &model::Chat) -> gtk::Box {
        let imp = self.imp();

        let header_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .halign(gtk::Align::Fill)
            .build();

        let avatar = ui::Avatar::new();
        avatar.set_size(96);
        avatar.set_halign(gtk::Align::Center);
        avatar.set_item(Some(chat.clone().upcast::<glib::Object>()));
        header_box.append(&avatar);

        let title_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .halign(gtk::Align::Center)
            .build();

        let name_label = gtk::Label::builder()
            .css_classes(["title-1"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .halign(gtk::Align::Center)
            .build();
        let chat_expression = Self::this_expression("chat");
        expressions::chat_display_name(&chat_expression).bind(&name_label, "label", Some(self));
        title_col.append(&name_label);

        let badges_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        imp.badges_box.set(badges_box.clone()).unwrap();
        title_col.append(&badges_box);

        let subtitle_label = gtk::Label::builder()
            .css_classes(["dim-label"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .halign(gtk::Align::Center)
            .build();
        imp.subtitle_label.set(subtitle_label.clone()).unwrap();
        title_col.append(&subtitle_label);

        header_box.append(&title_col);

        // Quick action pills
        let actions_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::Center)
            .margin_top(4)
            .build();

        // 1. Mute / Unmute pill
        let mute_btn = gtk::Button::builder().css_classes(["pill"]).build();
        imp.mute_button.set(mute_btn.clone()).unwrap();
        self.update_mute_button(chat);
        chat.connect_notify_local(
            Some("notification-settings"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat, _| {
                    obj.update_mute_button(chat);
                }
            ),
        );
        mute_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            move |_| {
                obj.toggle_mute(&chat);
            }
        ));
        actions_box.append(&mute_btn);

        // 2. Copy Username / Link pill
        let copy_link_btn = gtk::Button::builder()
            .css_classes(["pill"])
            .visible(false)
            .build();
        imp.copy_link_button.set(copy_link_btn.clone()).unwrap();
        copy_link_btn.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |btn| {
                if let Some(link) = obj.imp().copyable_link.borrow().as_deref() {
                    btn.clipboard().set_text(link);
                    obj.show_toast(&gettext("Copied to clipboard"));
                }
            }
        ));
        actions_box.append(&copy_link_btn);

        // 3. Leave / Block pill
        let danger_btn = gtk::Button::builder()
            .css_classes(["pill"])
            .visible(false)
            .build();
        imp.danger_button.set(danger_btn.clone()).unwrap();
        self.setup_danger_button(chat, &danger_btn);
        actions_box.append(&danger_btn);

        header_box.append(&actions_box);
        header_box
    }

    fn build_tabs_section(&self, chat: &model::Chat) -> gtk::Box {
        let imp = self.imp();
        let gen_rc = &imp.load_generation;

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .vexpand(true)
            .build();

        let view_stack = adw::ViewStack::builder()
            .vhomogeneous(false)
            .vexpand(true)
            .build();

        // Members tab (for BasicGroup and Supergroup)
        let supports_members = matches!(
            chat.chat_type(),
            model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
        );
        if supports_members {
            let members_tab = MembersTab::new(self, chat, gen_rc);
            let page = view_stack.add_titled_with_icon(
                members_tab.widget(),
                Some("members"),
                &gettext("Members"),
                "system-users-symbolic",
            );
            let initially_visible = match chat.chat_type() {
                model::ChatType::BasicGroup(_) => true,
                model::ChatType::Supergroup(sg) => !sg.is_channel(),
                _ => false,
            };
            page.set_visible(initially_visible);
            imp.members_page.set(page).unwrap();
            imp.members_tab.set(members_tab).unwrap();
        }

        // Media tab
        let media_tab = MediaTab::new(self, chat, gen_rc);
        view_stack.add_titled_with_icon(
            media_tab.widget(),
            Some("media"),
            &gettext("Media"),
            "image-x-generic-symbolic",
        );
        imp.media_tab.set(media_tab).unwrap();

        // Files tab
        let files_tab = SharedListTab::new(SharedListKind::Files, self, chat, gen_rc);
        view_stack.add_titled_with_icon(
            files_tab.widget(),
            Some("files"),
            &gettext("Files"),
            "folder-documents-symbolic",
        );
        imp.files_tab.set(files_tab).unwrap();

        // Links tab
        let links_tab = SharedListTab::new(SharedListKind::Links, self, chat, gen_rc);
        view_stack.add_titled_with_icon(
            links_tab.widget(),
            Some("links"),
            &gettext("Links"),
            "insert-link-symbolic",
        );
        imp.links_tab.set(links_tab).unwrap();

        // Audio tab
        let audio_tab = SharedListTab::new(SharedListKind::Audio, self, chat, gen_rc);
        view_stack.add_titled_with_icon(
            audio_tab.widget(),
            Some("audio"),
            &gettext("Audio"),
            "audio-x-generic-symbolic",
        );
        imp.audio_tab.set(audio_tab).unwrap();

        // Voice tab
        let voice_tab = SharedListTab::new(SharedListKind::Voice, self, chat, gen_rc);
        view_stack.add_titled_with_icon(
            voice_tab.widget(),
            Some("voice"),
            &gettext("Voice"),
            "audio-input-microphone-symbolic",
        );
        imp.voice_tab.set(voice_tab).unwrap();

        // Set initial active tab cleanly
        let initial_tab = match chat.chat_type() {
            model::ChatType::BasicGroup(_) => "members",
            model::ChatType::Supergroup(sg) if !sg.is_channel() => "members",
            _ => "media",
        };
        view_stack.set_visible_child_name(initial_tab);

        // Lazy-load each tab only when selected
        view_stack.connect_visible_child_name_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            move |stack| {
                if let Some(name) = stack.visible_child_name() {
                    obj.load_tab_by_name(&name, &chat);
                }
            }
        ));

        let view_switcher = adw::ViewSwitcher::builder()
            .stack(&view_stack)
            .policy(adw::ViewSwitcherPolicy::Narrow)
            .halign(gtk::Align::Fill)
            .build();

        imp.view_stack.set(view_stack.clone()).unwrap();

        container.append(&view_switcher);
        container.append(&view_stack);
        container
    }

    fn load_tab_by_name(&self, name: &str, chat: &model::Chat) {
        let imp = self.imp();
        let gen_rc = &imp.load_generation;
        match name {
            "members" => {
                if let Some(tab) = imp.members_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            "media" => {
                if let Some(tab) = imp.media_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            "files" => {
                if let Some(tab) = imp.files_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            "links" => {
                if let Some(tab) = imp.links_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            "audio" => {
                if let Some(tab) = imp.audio_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            "voice" => {
                if let Some(tab) = imp.voice_tab.get() {
                    tab.ensure_loaded(self, chat, gen_rc);
                }
            }
            _ => {}
        }
    }

    fn set_copyable_link(&self, link: Option<String>, is_private: bool) {
        let imp = self.imp();
        imp.copyable_link.replace(link.clone());
        if let Some(btn) = imp.copy_link_button.get() {
            if let Some(link_str) = link {
                let label = if is_private && link_str.starts_with('@') {
                    gettext("Copy Username")
                } else {
                    gettext("Copy Link")
                };
                btn.set_child(Some(&pill_button_content("edit-copy-symbolic", &label)));
                btn.set_tooltip_text(Some(&link_str));
                btn.set_visible(true);
            } else {
                btn.set_visible(false);
            }
        }
    }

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

    fn update_mute_button(&self, chat: &model::Chat) {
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

    fn toggle_mute(&self, chat: &model::Chat) {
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
        let client_id = chat.session_().client_().id();
        let expected_gen = self.imp().load_generation.get();
        let gen_rc = self.imp().load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::set_chat_notification_settings(
                    chat_id, settings, client_id,
                )
                .await
                {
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

    fn setup_danger_button(&self, chat: &model::Chat, btn: &gtk::Button) {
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

    fn update_block_button(&self, chat: &model::Chat) {
        let Some(btn) = self.imp().danger_button.get() else {
            return;
        };
        let blocked = self.is_user_blocked(chat);
        btn.set_visible(true);
        if blocked {
            btn.remove_css_class("destructive-action");
            btn.set_child(Some(&pill_button_content(
                "emblem-ok-symbolic",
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

                match tdlib::functions::set_message_sender_block_list(sender, block_list, client_id)
                    .await
                {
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
        let client_id = chat.session_().client_().id();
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

                match tdlib::functions::leave_chat(chat_id, client_id).await {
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

    fn update_badges(
        &self,
        verification: Option<&tdlib::types::VerificationStatus>,
        is_premium: bool,
    ) {
        let Some(badges_box) = self.imp().badges_box.get() else {
            return;
        };
        while let Some(child) = badges_box.first_child() {
            badges_box.remove(&child);
        }

        let mut any = false;

        if let Some(v) = verification {
            if v.is_verified {
                badges_box.append(&build_badge(
                    "emblem-ok-symbolic",
                    &gettext("Verified"),
                    "accent",
                    &gettext("Verified by Telegram"),
                ));
                any = true;
            }
            if v.is_scam {
                badges_box.append(&build_badge(
                    "dialog-warning-symbolic",
                    &gettext("SCAM"),
                    "error",
                    &gettext("Marked as Scam by Telegram"),
                ));
                any = true;
            }
            if v.is_fake {
                badges_box.append(&build_badge(
                    "dialog-warning-symbolic",
                    &gettext("FAKE"),
                    "warning",
                    &gettext("Marked as Fake by Telegram"),
                ));
                any = true;
            }
        }

        if is_premium {
            badges_box.append(&build_badge(
                "starred-symbolic",
                &gettext("Premium"),
                "accent",
                &gettext("Telegram Premium"),
            ));
            any = true;
        }

        badges_box.set_visible(any);
    }

    fn clear_detail_rows(&self) {
        let imp = self.imp();
        if let Some(group) = imp.details_group.get() {
            for row in imp.detail_rows.borrow_mut().drain(..) {
                group.remove(&row);
            }
            group.set_visible(false);
        }
    }

    fn add_detail_row(&self, title: &str, value: &str, copyable: bool) {
        let imp = self.imp();
        let Some(group) = imp.details_group.get() else {
            return;
        };

        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(value)
            .css_classes(["property"])
            .build();
        row.set_use_markup(false);

        if copyable {
            let copy_val = value.to_string();
            row.set_activatable(true);
            let copy_icon = gtk::Image::builder()
                .icon_name("edit-copy-symbolic")
                .css_classes(["dim-label"])
                .valign(gtk::Align::Center)
                .build();
            row.add_suffix(&copy_icon);
            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |r| {
                    r.clipboard().set_text(&copy_val);
                    obj.show_toast(&gettext("Copied to clipboard"));
                }
            ));
        }

        group.add(&row);
        group.set_visible(true);
        imp.detail_rows.borrow_mut().push(row);
    }

    fn setup_user_profile(&self, chat: &model::Chat, user: &model::User) {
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
        let client_id = chat.session_().client_().id();
        let expected_gen = imp.load_generation.get();
        let gen_rc = imp.load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let (user_res, full_res) = futures::future::join(
                    tdlib::functions::get_user(user_id, client_id),
                    tdlib::functions::get_user_full_info(user_id, client_id),
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                let td_user = match user_res {
                    Ok(tdlib::enums::User::User(u)) => Some(u),
                    Err(e) => {
                        log::warn!("Failed to get user {user_id}: {e:?}");
                        None
                    }
                };

                if let Some(ref u) = td_user {
                    obj.update_badges(u.verification_status.as_ref(), u.is_premium);
                }

                let full_info = match full_res {
                    Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => Some(info),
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

    fn setup_basic_group_profile(&self, chat: &model::Chat, basic_group: &model::BasicGroup) {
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
        let client_id = session.client_().id();
        let expected_gen = imp.load_generation.get();
        let gen_rc = imp.load_generation.clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                match tdlib::functions::get_basic_group_full_info(basic_group_id, client_id).await {
                    Ok(tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info)) => {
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

    fn setup_supergroup_profile(&self, chat: &model::Chat, supergroup: &model::Supergroup) {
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
        let client_id = session.client_().id();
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
                    tdlib::functions::get_supergroup(supergroup_id, client_id),
                    tdlib::functions::get_supergroup_full_info(supergroup_id, client_id),
                )
                .await;

                if gen_rc.get() != expected_gen {
                    return;
                }

                let td_sg = match sg_res {
                    Ok(tdlib::enums::Supergroup::Supergroup(sg)) => Some(sg),
                    Err(e) => {
                        log::warn!("Failed to get supergroup {supergroup_id}: {e:?}");
                        None
                    }
                };

                if let Some(ref sg) = td_sg {
                    obj.update_badges(sg.verification_status.as_ref(), false);
                }

                let full_info = match full_res {
                    Ok(tdlib::enums::SupergroupFullInfo::SupergroupFullInfo(info)) => Some(info),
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
                    } else if let Ok(tdlib::enums::Chat::Chat(td_linked)) =
                        tdlib::functions::get_chat(linked_id, client_id).await
                    {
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

fn pill_button_content(icon_name: &str, label: &str) -> gtk::Box {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    let icon = gtk::Image::from_icon_name(icon_name);
    let text = gtk::Label::new(Some(label));
    content.append(&icon);
    content.append(&text);
    content
}

fn build_badge(icon_name: &str, text: &str, css_class: &str, tooltip: &str) -> gtk::Box {
    let badge = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .tooltip_text(tooltip)
        .build();
    let icon = gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(14)
        .css_classes([css_class])
        .build();
    let label = gtk::Label::builder()
        .label(text)
        .css_classes(["caption", css_class])
        .build();
    badge.append(&icon);
    badge.append(&label);
    badge
}
