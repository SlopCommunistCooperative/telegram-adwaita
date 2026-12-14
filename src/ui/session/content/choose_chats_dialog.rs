//! A reusable dialog to pick one or more chats / users.
//!
//! It is used for:
//! * `KeyboardButtonType::RequestUsers` (`share_users_with_bot`),
//! * `KeyboardButtonType::RequestChat` (`share_chat_with_bot`),
//! * `InlineKeyboardButtonType::SwitchInline` with a chosen target chat.
//!
//! Usage:
//!
//! ```ignore
//! let filter = ChooseChatsFilter::for_request_users(&request);
//! if let Some(chats) = ChooseChatsDialog::choose(&widget, &session, "Share users", filter).await {
//!     // ...
//! }
//! ```

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::gio;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;

/// The coarse kind of a chat, as relevant for the selection filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatKind {
    /// A private chat with a regular user.
    User,
    /// A private chat with a bot.
    Bot,
    /// A basic group or a (non-channel) supergroup.
    Group,
    /// A channel.
    Channel,
    /// A secret chat (never selectable).
    Secret,
}

/// A lightweight, GObject-free description of a chat used by [`ChooseChatsFilter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChatCandidate {
    pub(crate) kind: ChatKind,
    /// `None` if unknown.
    pub(crate) is_forum: Option<bool>,
    /// `None` if unknown.
    pub(crate) has_username: Option<bool>,
    pub(crate) is_own_chat: bool,
}

impl ChatCandidate {
    pub(crate) fn from_chat(chat: &model::Chat) -> Self {
        let is_own_chat = chat.is_own_chat();
        match chat.chat_type() {
            model::ChatType::Private(user) => Self {
                kind: if user.is_bot() {
                    ChatKind::Bot
                } else {
                    ChatKind::User
                },
                is_forum: Some(false),
                has_username: Some(!user.username().is_empty()),
                is_own_chat,
            },
            model::ChatType::Secret(_) => Self {
                kind: ChatKind::Secret,
                is_forum: Some(false),
                has_username: Some(false),
                is_own_chat,
            },
            model::ChatType::BasicGroup(_) => Self {
                kind: ChatKind::Group,
                is_forum: Some(false),
                has_username: Some(false),
                is_own_chat,
            },
            model::ChatType::Supergroup(supergroup) => Self {
                kind: if supergroup.is_channel() {
                    ChatKind::Channel
                } else {
                    ChatKind::Group
                },
                is_forum: None,
                has_username: None,
                is_own_chat,
            },
        }
    }
}

/// Describes which chats can be selected and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChooseChatsFilter {
    pub(crate) allow_users: bool,
    pub(crate) allow_bots: bool,
    pub(crate) allow_groups: bool,
    pub(crate) allow_channels: bool,
    /// Whether the "Saved Messages" chat can be selected.
    pub(crate) allow_own_chat: bool,
    /// `Some(true)`: only bots, `Some(false)`: only non-bot users.
    pub(crate) restrict_is_bot: Option<bool>,
    /// `Some(true)`: only forums, `Some(false)`: only non-forums.
    pub(crate) restrict_is_forum: Option<bool>,
    /// `Some(true)`: only chats with a username, `Some(false)`: only without.
    pub(crate) restrict_has_username: Option<bool>,
    /// Maximum number of selectable chats. `1` means single selection.
    pub(crate) max_quantity: u32,
}

impl Default for ChooseChatsFilter {
    fn default() -> Self {
        Self {
            allow_users: true,
            allow_bots: true,
            allow_groups: true,
            allow_channels: true,
            allow_own_chat: true,
            restrict_is_bot: None,
            restrict_is_forum: None,
            restrict_has_username: None,
            max_quantity: 1,
        }
    }
}

impl ChooseChatsFilter {
    /// Filter for `KeyboardButtonType::RequestUsers`.
    pub(crate) fn for_request_users(
        request: &tdlib::types::KeyboardButtonTypeRequestUsers,
    ) -> Self {
        Self {
            allow_users: true,
            allow_bots: true,
            allow_groups: false,
            allow_channels: false,
            allow_own_chat: true,
            restrict_is_bot: request.restrict_user_is_bot.then_some(request.user_is_bot),
            restrict_is_forum: None,
            restrict_has_username: None,
            max_quantity: request.max_quantity.max(1) as u32,
        }
    }

    /// Filter for `KeyboardButtonType::RequestChat`.
    pub(crate) fn for_request_chat(request: &tdlib::types::KeyboardButtonTypeRequestChat) -> Self {
        Self {
            allow_users: false,
            allow_bots: false,
            allow_groups: !request.chat_is_channel,
            allow_channels: request.chat_is_channel,
            allow_own_chat: false,
            restrict_is_bot: None,
            restrict_is_forum: request
                .restrict_chat_is_forum
                .then_some(request.chat_is_forum),
            restrict_has_username: request
                .restrict_chat_has_username
                .then_some(request.chat_has_username),
            max_quantity: 1,
        }
    }

    /// Filter for `InlineKeyboardButtonType::SwitchInline` with a chosen target chat.
    pub(crate) fn for_target_chat_types(types: &tdlib::types::TargetChatTypes) -> Self {
        Self {
            allow_users: types.allow_user_chats,
            allow_bots: types.allow_bot_chats,
            allow_groups: types.allow_group_chats,
            allow_channels: types.allow_channel_chats,
            allow_own_chat: types.allow_user_chats,
            ..Self::default()
        }
    }

    pub(crate) fn is_multi(&self) -> bool {
        self.max_quantity > 1
    }

    /// Returns `true` if a chat matching `candidate` can be selected.
    pub(crate) fn matches(&self, candidate: &ChatCandidate) -> bool {
        let kind_allowed = match candidate.kind {
            ChatKind::User => self.allow_users,
            ChatKind::Bot => self.allow_bots,
            ChatKind::Group => self.allow_groups,
            ChatKind::Channel => self.allow_channels,
            ChatKind::Secret => false,
        };
        if !kind_allowed {
            return false;
        }

        if candidate.is_own_chat && !self.allow_own_chat {
            return false;
        }

        if matches!(candidate.kind, ChatKind::User | ChatKind::Bot) {
            if let Some(want_bot) = self.restrict_is_bot {
                if want_bot != (candidate.kind == ChatKind::Bot) {
                    return false;
                }
            }
        }

        if let (Some(want), Some(actual)) = (self.restrict_is_forum, candidate.is_forum) {
            if want != actual {
                return false;
            }
        }

        if let (Some(want), Some(actual)) = (self.restrict_has_username, candidate.has_username) {
            if want != actual {
                return false;
            }
        }

        true
    }

    pub(crate) fn matches_chat(&self, chat: &model::Chat) -> bool {
        self.matches(&ChatCandidate::from_chat(chat))
    }
}

/// Case-insensitive title match used by the search entry.
pub(crate) fn title_matches_query(title: &str, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || title.to_lowercase().contains(&query)
}

mod item {
    use super::*;

    mod imp {
        use super::*;

        #[derive(Debug, Default, Properties)]
        #[properties(wrapper_type = super::ChooseChatItem)]
        pub(crate) struct ChooseChatItem {
            #[property(get, set, construct_only)]
            pub(super) chat: RefCell<Option<model::Chat>>,
            #[property(get, set)]
            pub(super) selected: Cell<bool>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for ChooseChatItem {
            const NAME: &'static str = "PaplChooseChatItem";
            type Type = super::ChooseChatItem;
        }

        impl ObjectImpl for ChooseChatItem {
            fn properties() -> &'static [glib::ParamSpec] {
                Self::derived_properties()
            }

            fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
                self.derived_set_property(id, value, pspec)
            }

            fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
                self.derived_property(id, pspec)
            }
        }
    }

    glib::wrapper! {
        pub(crate) struct ChooseChatItem(ObjectSubclass<imp::ChooseChatItem>);
    }

    impl ChooseChatItem {
        pub(crate) fn new(chat: &model::Chat, selected: bool) -> Self {
            glib::Object::builder()
                .property("chat", chat)
                .property("selected", selected)
                .build()
        }

        pub(crate) fn chat_(&self) -> model::Chat {
            self.chat().unwrap()
        }
    }
}

use self::item::ChooseChatItem;

/// Widgets that are updated when a `GtkListItem` is bound to a [`ChooseChatItem`].
struct RowWidgets {
    avatar: ui::Avatar,
    label: gtk::Label,
    subtitle: gtk::Label,
    check: gtk::CheckButton,
    binding: Option<glib::Binding>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChooseChatsDialog {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) filter: RefCell<ChooseChatsFilter>,
        pub(super) selected_ids: RefCell<Vec<i64>>,
        pub(super) rebuild_pending: Cell<bool>,
        pub(super) done: Cell<bool>,
        pub(super) result_sender: RefCell<Option<async_channel::Sender<Option<Vec<model::Chat>>>>>,
        pub(super) toast_overlay: OnceCell<adw::ToastOverlay>,
        pub(super) window_title: OnceCell<adw::WindowTitle>,
        pub(super) select_button: OnceCell<gtk::Button>,
        pub(super) search_entry: OnceCell<gtk::SearchEntry>,
        pub(super) store: OnceCell<gio::ListStore>,
        pub(super) search_filter: OnceCell<gtk::CustomFilter>,
        pub(super) list_view: OnceCell<gtk::ListView>,
        pub(super) list_handlers: RefCell<Vec<(gio::ListModel, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChooseChatsDialog {
        const NAME: &'static str = "PaplChooseChatsDialog";
        type Type = super::ChooseChatsDialog;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for ChooseChatsDialog {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            for (model, handler) in self.list_handlers.take() {
                model.disconnect(handler);
            }
        }
    }

    impl WidgetImpl for ChooseChatsDialog {}
    impl AdwDialogImpl for ChooseChatsDialog {}
}

glib::wrapper! {
    pub(crate) struct ChooseChatsDialog(ObjectSubclass<imp::ChooseChatsDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ChooseChatsDialog {
    /// Presents the dialog on top of `parent` and resolves with the chosen chats,
    /// or `None` if the dialog was dismissed.
    pub(crate) async fn choose(
        parent: &impl IsA<gtk::Widget>,
        session: &model::ClientStateSession,
        title: &str,
        filter: ChooseChatsFilter,
    ) -> Option<Vec<model::Chat>> {
        let (sender, receiver) = async_channel::bounded(1);

        let dialog: Self = glib::Object::new();
        dialog.setup(session, title, filter, sender);
        dialog.present(Some(parent));

        receiver.recv().await.ok().flatten()
    }

    /// Like [`Self::choose`], but resolves with the ids of the chosen chats. For
    /// private chats the chat id equals the user id.
    pub(crate) async fn choose_ids(
        parent: &impl IsA<gtk::Widget>,
        session: &model::ClientStateSession,
        title: &str,
        filter: ChooseChatsFilter,
    ) -> Option<Vec<i64>> {
        Self::choose(parent, session, title, filter)
            .await
            .map(|chats| chats.iter().map(|c| c.id()).collect())
    }

    fn setup(
        &self,
        session: &model::ClientStateSession,
        title: &str,
        filter: ChooseChatsFilter,
        sender: async_channel::Sender<Option<Vec<model::Chat>>>,
    ) {
        let imp = self.imp();

        imp.session.set(Some(session));
        let is_multi = filter.is_multi();
        imp.filter.replace(filter);
        imp.result_sender.replace(Some(sender));

        self.set_title(title);
        if let Some(window_title) = imp.window_title.get() {
            window_title.set_title(title);
        }
        if let Some(select_button) = imp.select_button.get() {
            select_button.set_visible(is_multi);
        }

        // Keep the list in sync while TDLib loads more chats.
        let lists = [
            session.main_chat_list().upcast::<gio::ListModel>(),
            session.archive_chat_list().upcast::<gio::ListModel>(),
        ];
        for list in lists {
            let handler = list.connect_items_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _, _, _| obj.schedule_rebuild()
            ));
            imp.list_handlers.borrow_mut().push((list, handler));
        }

        self.rebuild_store();
        self.update_header();

        self.connect_closed(|dialog| {
            dialog.finish(None);
        });
    }

    fn build_ui(&self) {
        let imp = self.imp();

        self.set_content_width(400);
        self.set_content_height(520);

        let toast_overlay = adw::ToastOverlay::new();
        let toolbar_view = adw::ToolbarView::new();

        let header_bar = adw::HeaderBar::new();
        let window_title = adw::WindowTitle::new("", "");
        header_bar.set_title_widget(Some(&window_title));

        let select_button = gtk::Button::builder()
            .label(gettext("Select"))
            .css_classes(["suggested-action"])
            .sensitive(false)
            .visible(false)
            .build();
        select_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.finish_with_selection()
        ));
        header_bar.pack_end(&select_button);
        toolbar_view.add_top_bar(&header_bar);

        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search chats…"))
            .hexpand(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        toolbar_view.add_top_bar(&search_entry);

        let search_filter = gtk::CustomFilter::new(clone!(
            #[weak]
            search_entry,
            #[upgrade_or]
            true,
            move |obj| {
                let Some(item) = obj.downcast_ref::<ChooseChatItem>() else {
                    return false;
                };
                let query = search_entry.text();
                if query.trim().is_empty() {
                    return true;
                }
                let chat = item.chat_();
                if title_matches_query(&chat_display_title(&chat), &query) {
                    return true;
                }
                // Also match the username of private chats.
                chat.chat_type().user().is_some_and(|user| {
                    let username = user.username();
                    !username.is_empty()
                        && title_matches_query(&username, query.trim().trim_start_matches('@'))
                })
            }
        ));
        search_entry.connect_search_changed(clone!(
            #[weak]
            search_filter,
            move |_| search_filter.changed(gtk::FilterChange::Different)
        ));

        let store = gio::ListStore::new::<ChooseChatItem>();
        let filter_model =
            gtk::FilterListModel::new(Some(store.clone()), Some(search_filter.clone()));
        let selection = gtk::NoSelection::new(Some(filter_model));

        let rows: Rc<RefCell<HashMap<gtk::ListItem, RowWidgets>>> = Rc::default();
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(clone!(
            #[strong]
            rows,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs to be a GtkListItem");

                let row = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .spacing(12)
                    .margin_start(12)
                    .margin_end(12)
                    .margin_top(8)
                    .margin_bottom(8)
                    .build();

                let check = gtk::CheckButton::builder()
                    .can_target(false)
                    .can_focus(false)
                    .valign(gtk::Align::Center)
                    .visible(false)
                    .build();

                let avatar = ui::Avatar::new();
                avatar.set_size(36);

                let text_box = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .valign(gtk::Align::Center)
                    .hexpand(true)
                    .build();

                let label = gtk::Label::builder()
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .single_line_mode(true)
                    .build();
                let subtitle = gtk::Label::builder()
                    .xalign(0.0)
                    .css_classes(["caption", "dim-label"])
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .single_line_mode(true)
                    .visible(false)
                    .build();
                text_box.append(&label);
                text_box.append(&subtitle);

                row.append(&check);
                row.append(&avatar);
                row.append(&text_box);
                list_item.set_child(Some(&row));

                rows.borrow_mut().insert(
                    list_item.clone(),
                    RowWidgets {
                        avatar,
                        label,
                        subtitle,
                        check,
                        binding: None,
                    },
                );
            }
        ));

        factory.connect_bind(clone!(
            #[strong]
            rows,
            #[weak(rename_to = obj)]
            self,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs to be a GtkListItem");
                let Some(item) = list_item.item().and_downcast::<ChooseChatItem>() else {
                    return;
                };
                let Some(chat) = item.chat() else {
                    return;
                };

                let mut rows = rows.borrow_mut();
                let Some(widgets) = rows.get_mut(list_item) else {
                    return;
                };

                widgets.avatar.set_item(Some(chat.clone().upcast()));
                if chat.is_own_chat() {
                    widgets
                        .avatar
                        .set_custom_text(Some(&gettext("Saved Messages")));
                } else {
                    widgets.avatar.set_custom_text(None);
                }
                widgets.label.set_text(&chat_display_title(&chat));

                let subtitle = chat_subtitle(&chat);
                widgets.subtitle.set_text(&subtitle);
                widgets.subtitle.set_visible(!subtitle.is_empty());

                widgets
                    .check
                    .set_visible(obj.imp().filter.borrow().is_multi());
                if let Some(old) = widgets.binding.take() {
                    old.unbind();
                }
                widgets.binding = Some(
                    item.bind_property("selected", &widgets.check, "active")
                        .sync_create()
                        .build(),
                );
            }
        ));

        factory.connect_unbind(clone!(
            #[strong]
            rows,
            move |_, list_item| {
                let list_item = list_item
                    .downcast_ref::<gtk::ListItem>()
                    .expect("Needs to be a GtkListItem");
                if let Some(widgets) = rows.borrow_mut().get_mut(list_item) {
                    if let Some(binding) = widgets.binding.take() {
                        binding.unbind();
                    }
                    widgets.avatar.set_item(None::<glib::Object>);
                }
            }
        ));

        factory.connect_teardown(clone!(
            #[strong]
            rows,
            move |_, list_item| {
                if let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() {
                    rows.borrow_mut().remove(list_item);
                }
            }
        ));

        let list_view = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .single_click_activate(true)
            .css_classes(["navigation-sidebar"])
            .build();

        list_view.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |lv, pos| {
                let Some(item) = lv
                    .model()
                    .and_then(|m| m.item(pos))
                    .and_downcast::<ChooseChatItem>()
                else {
                    return;
                };
                obj.activate_item(&item);
            }
        ));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list_view)
            .build();

        toolbar_view.set_content(Some(&scrolled));
        toast_overlay.set_child(Some(&toolbar_view));
        self.set_child(Some(&toast_overlay));
        self.set_focus(Some(&search_entry));

        let _ = imp.toast_overlay.set(toast_overlay);
        let _ = imp.window_title.set(window_title);
        let _ = imp.select_button.set(select_button);
        let _ = imp.search_entry.set(search_entry);
        let _ = imp.store.set(store);
        let _ = imp.search_filter.set(search_filter);
        let _ = imp.list_view.set(list_view);
    }

    /// Coalesces bursts of `items-changed` into a single rebuild.
    fn schedule_rebuild(&self) {
        let imp = self.imp();
        if imp.rebuild_pending.replace(true) {
            return;
        }
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                obj.imp().rebuild_pending.set(false);
                obj.rebuild_store();
            }
        ));
    }

    /// Re-collects the selectable chats from the session chat lists.
    fn rebuild_store(&self) {
        let imp = self.imp();
        let (Some(session), Some(store)) = (imp.session.upgrade(), imp.store.get()) else {
            return;
        };

        let filter = imp.filter.borrow().clone();
        let selected: HashSet<i64> = imp.selected_ids.borrow().iter().copied().collect();

        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for list in [session.main_chat_list(), session.archive_chat_list()] {
            for i in 0..list.n_items() {
                let Some(chat) = list
                    .item(i)
                    .and_downcast::<model::ChatListItem>()
                    .and_then(|item| item.chat())
                else {
                    continue;
                };
                if filter.matches_chat(&chat) && seen.insert(chat.id()) {
                    let is_selected = selected.contains(&chat.id());
                    items.push(ChooseChatItem::new(&chat, is_selected));
                }
            }
        }

        store.splice(0, store.n_items(), &items);
    }

    fn activate_item(&self, item: &ChooseChatItem) {
        let imp = self.imp();
        let chat = item.chat_();
        let filter = imp.filter.borrow().clone();

        if !filter.is_multi() {
            self.finish(Some(vec![chat]));
            self.force_close();
            return;
        }

        let id = chat.id();
        let mut selected = imp.selected_ids.borrow_mut();
        if let Some(pos) = selected.iter().position(|&s| s == id) {
            selected.remove(pos);
            item.set_selected(false);
        } else if (selected.len() as u32) < filter.max_quantity {
            selected.push(id);
            item.set_selected(true);
        } else {
            drop(selected);
            self.toast(&gettext_f(
                "You can select up to {count} chats",
                &[("count", &filter.max_quantity.to_string())],
            ));
            return;
        }
        drop(selected);

        self.update_header();
    }

    fn update_header(&self) {
        let imp = self.imp();
        let filter = imp.filter.borrow();
        let count = imp.selected_ids.borrow().len();

        if let Some(window_title) = imp.window_title.get() {
            if filter.is_multi() {
                window_title.set_subtitle(&gettext_f(
                    "{selected} of {max} selected",
                    &[
                        ("selected", &count.to_string()),
                        ("max", &filter.max_quantity.to_string()),
                    ],
                ));
            } else {
                window_title.set_subtitle("");
            }
        }
        if let Some(select_button) = imp.select_button.get() {
            select_button.set_sensitive(count > 0);
        }
    }

    fn finish_with_selection(&self) {
        let imp = self.imp();
        let Some(session) = imp.session.upgrade() else {
            return;
        };

        let chats: Vec<model::Chat> = imp
            .selected_ids
            .borrow()
            .iter()
            .filter_map(|&id| session.try_chat(id))
            .collect();
        if chats.is_empty() {
            return;
        }

        self.finish(Some(chats));
        self.force_close();
    }

    /// Sends the result to the awaiting caller (only once).
    fn finish(&self, result: Option<Vec<model::Chat>>) {
        let imp = self.imp();
        if imp.done.replace(true) {
            return;
        }
        if let Some(sender) = imp.result_sender.take() {
            let _ = sender.try_send(result);
        }
    }

    fn force_close(&self) {
        self.close();
    }

    fn toast(&self, title: &str) {
        if let Some(overlay) = self.imp().toast_overlay.get() {
            overlay.add_toast(
                adw::Toast::builder()
                    .title(title)
                    .timeout(3)
                    .priority(adw::ToastPriority::High)
                    .build(),
            );
        }
    }
}

fn chat_display_title(chat: &model::Chat) -> String {
    if chat.is_own_chat() {
        gettext("Saved Messages")
    } else {
        chat.title()
    }
}

fn chat_subtitle(chat: &model::Chat) -> String {
    match chat.chat_type().user() {
        Some(user) if !chat.is_own_chat() && !user.username().is_empty() => {
            format!("@{}", user.username())
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(kind: ChatKind) -> ChatCandidate {
        ChatCandidate {
            kind,
            is_forum: Some(false),
            has_username: Some(false),
            is_own_chat: false,
        }
    }

    #[test]
    fn default_filter_accepts_everything_but_secret_chats() {
        let filter = ChooseChatsFilter::default();
        assert!(filter.matches(&candidate(ChatKind::User)));
        assert!(filter.matches(&candidate(ChatKind::Bot)));
        assert!(filter.matches(&candidate(ChatKind::Group)));
        assert!(filter.matches(&candidate(ChatKind::Channel)));
        assert!(!filter.matches(&candidate(ChatKind::Secret)));
        assert!(!filter.is_multi());
    }

    #[test]
    fn request_users_filter_restricts_bots_and_sets_quantity() {
        let mut request = tdlib::types::KeyboardButtonTypeRequestUsers {
            id: 1,
            restrict_user_is_bot: true,
            user_is_bot: true,
            restrict_user_is_premium: false,
            user_is_premium: false,
            max_quantity: 3,
            request_name: false,
            request_username: false,
            request_photo: false,
        };

        let only_bots = ChooseChatsFilter::for_request_users(&request);
        assert!(only_bots.is_multi());
        assert_eq!(only_bots.max_quantity, 3);
        assert!(only_bots.matches(&candidate(ChatKind::Bot)));
        assert!(!only_bots.matches(&candidate(ChatKind::User)));
        assert!(!only_bots.matches(&candidate(ChatKind::Group)));

        request.user_is_bot = false;
        let only_humans = ChooseChatsFilter::for_request_users(&request);
        assert!(only_humans.matches(&candidate(ChatKind::User)));
        assert!(!only_humans.matches(&candidate(ChatKind::Bot)));

        request.restrict_user_is_bot = false;
        request.max_quantity = 0;
        let any_user = ChooseChatsFilter::for_request_users(&request);
        assert!(any_user.matches(&candidate(ChatKind::User)));
        assert!(any_user.matches(&candidate(ChatKind::Bot)));
        assert_eq!(any_user.max_quantity, 1);
        assert!(!any_user.is_multi());
    }

    #[test]
    fn request_chat_filter_separates_groups_from_channels() {
        let mut request = tdlib::types::KeyboardButtonTypeRequestChat {
            id: 7,
            chat_is_channel: false,
            restrict_chat_is_forum: false,
            chat_is_forum: false,
            restrict_chat_has_username: false,
            chat_has_username: false,
            chat_is_created: false,
            user_administrator_rights: None,
            bot_administrator_rights: None,
            bot_is_member: false,
            request_title: false,
            request_username: false,
            request_photo: false,
        };

        let groups = ChooseChatsFilter::for_request_chat(&request);
        assert!(groups.matches(&candidate(ChatKind::Group)));
        assert!(!groups.matches(&candidate(ChatKind::Channel)));
        assert!(!groups.matches(&candidate(ChatKind::User)));

        request.chat_is_channel = true;
        let channels = ChooseChatsFilter::for_request_chat(&request);
        assert!(channels.matches(&candidate(ChatKind::Channel)));
        assert!(!channels.matches(&candidate(ChatKind::Group)));
    }

    #[test]
    fn forum_and_username_restrictions_ignore_unknown_values() {
        let request = tdlib::types::KeyboardButtonTypeRequestChat {
            id: 7,
            chat_is_channel: false,
            restrict_chat_is_forum: true,
            chat_is_forum: true,
            restrict_chat_has_username: true,
            chat_has_username: true,
            chat_is_created: false,
            user_administrator_rights: None,
            bot_administrator_rights: None,
            bot_is_member: false,
            request_title: false,
            request_username: false,
            request_photo: false,
        };
        let filter = ChooseChatsFilter::for_request_chat(&request);

        // Known values must match the restriction.
        let mut group = candidate(ChatKind::Group);
        assert!(!filter.matches(&group));
        group.is_forum = Some(true);
        group.has_username = Some(true);
        assert!(filter.matches(&group));

        // Unknown values are accepted (and validated later by TDLib).
        group.is_forum = None;
        group.has_username = None;
        assert!(filter.matches(&group));
    }

    #[test]
    fn target_chat_types_filter_maps_each_flag() {
        let types = tdlib::types::TargetChatTypes {
            allow_user_chats: true,
            allow_bot_chats: false,
            allow_group_chats: false,
            allow_channel_chats: true,
        };
        let filter = ChooseChatsFilter::for_target_chat_types(&types);
        assert!(filter.matches(&candidate(ChatKind::User)));
        assert!(!filter.matches(&candidate(ChatKind::Bot)));
        assert!(!filter.matches(&candidate(ChatKind::Group)));
        assert!(filter.matches(&candidate(ChatKind::Channel)));
    }

    #[test]
    fn own_chat_can_be_excluded() {
        let mut own = candidate(ChatKind::User);
        own.is_own_chat = true;

        let mut filter = ChooseChatsFilter::default();
        assert!(filter.matches(&own));
        filter.allow_own_chat = false;
        assert!(!filter.matches(&own));
    }

    #[test]
    fn title_query_matching_is_case_insensitive_and_trimmed() {
        assert!(title_matches_query("Telegram Bot", ""));
        assert!(title_matches_query("Telegram Bot", "  "));
        assert!(title_matches_query("Telegram Bot", "tele"));
        assert!(title_matches_query("Telegram Bot", " BOT "));
        assert!(!title_matches_query("Telegram Bot", "xyz"));
    }
}
