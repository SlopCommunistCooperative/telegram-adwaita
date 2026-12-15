mod actions;
mod profile;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use super::list_tabs::SharedListKind;
use super::list_tabs::SharedListTab;
use super::media_tab::MediaTab;
use super::members_tab::MembersTab;
use crate::expressions;
use crate::model;
use crate::ui;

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

    #[cfg(feature = "showcase")]
    pub(crate) fn select_tab(&self, name: &str) {
        if let Some(stack) = self.imp().view_stack.get() {
            stack.set_visible_child_name(name);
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

    pub(super) fn load_tab_by_name(&self, name: &str, chat: &model::Chat) {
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

    pub(super) fn set_copyable_link(&self, link: Option<String>, is_private: bool) {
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

    pub(super) fn update_badges(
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
                    "tg-circle-check-filled-symbolic",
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

    pub(super) fn clear_detail_rows(&self) {
        let imp = self.imp();
        if let Some(group) = imp.details_group.get() {
            for row in imp.detail_rows.borrow_mut().drain(..) {
                group.remove(&row);
            }
            group.set_visible(false);
        }
    }

    pub(super) fn add_detail_row(&self, title: &str, value: &str, copyable: bool) {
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
}

pub(super) fn pill_button_content(icon_name: &str, label: &str) -> gtk::Box {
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
