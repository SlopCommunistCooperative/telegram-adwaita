use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use futures::Future;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::expressions;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_history.ui")]
    pub(crate) struct ChatHistory {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) chat_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) model: RefCell<Option<model::ChatHistoryModel>>,
        pub(super) message_menu: OnceCell<gtk::PopoverMenu>,
        pub(super) is_auto_scrolling: Cell<bool>,
        pub(super) is_loading_messages: Cell<bool>,
        pub(super) last_upper: Cell<f64>,
        pub(super) sticky: Cell<bool>,
        pub(super) viewed_message_ids: RefCell<HashSet<i64>>,
        pub(super) viewed_message_ids_changed: Cell<bool>,
        pub(super) view_messages_timer: RefCell<Option<glib::SourceId>>,
        pub(super) active_topic_id: Cell<Option<i32>>,
        pub(super) search_bar: OnceCell<ui::ChatSearchBar>,
        pub(super) pinned_bar: OnceCell<ui::PinnedMessageBar>,
        pub(super) forum_topics_bar: OnceCell<ui::ForumTopicsBar>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) search_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) top_bars_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) background: TemplateChild<ui::Background>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) chat_action_bar: TemplateChild<ui::ChatActionBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistory {
        const NAME: &'static str = "PaplChatHistory";
        type Type = super::ChatHistory;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("chat-history.view-info", None, move |widget, _, _| {
                widget.open_info_dialog();
            });
            klass.install_action("chat-history.toggle-search", None, move |widget, _, _| {
                widget.toggle_search();
            });
            klass.install_action("chat-history.refresh-pinned", None, move |widget, _, _| {
                if let Some(bar) = widget.imp().pinned_bar.get() {
                    bar.refresh();
                }
            });
            klass.add_binding_action(
                gdk::Key::f,
                gdk::ModifierType::CONTROL_MASK,
                "chat-history.toggle-search",
            );
            klass.install_action("chat-history.scroll-down", None, move |widget, _, _| {
                widget.scroll_down();
            });
            klass.install_action(
                "chat-history.reply",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.imp().chat_action_bar.reply_to_message_id(message_id);
                },
            );
            klass.install_action(
                "chat-history.edit",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.imp().chat_action_bar.edit_message_id(message_id);
                },
            );
            klass.install_action_async(
                "chat-history.leave-chat",
                None,
                |widget, _, _| async move {
                    widget.show_leave_chat_dialog().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatHistory {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("sticky")
                        .read_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "chat" => {
                    let chat = value.get().unwrap();
                    obj.set_chat(chat);
                }
                "sticky" => obj.set_sticky(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "sticky" => obj.sticky().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.setup_expressions();
            obj.setup_list_factory();
            obj.setup_top_bars();

            let adj = self.list_view.vadjustment().unwrap();
            adj.connect_value_changed(clone!(#[weak] obj, move |adj| {
                obj.schedule_view_messages();

                let imp = obj.imp();

                if imp.is_loading_messages.get() {
                    return;
                }

                let at_bottom = adj.value() + adj.page_size() >= adj.upper() - 1.0;

                if imp.is_auto_scrolling.get() {
                    if at_bottom {
                        imp.is_auto_scrolling.set(false);
                        obj.set_sticky(true);
                    }
                } else {
                    obj.set_sticky(at_bottom);

                    if adj.value() >= adj.page_size() * 2.5 && adj.upper() > adj.page_size() * 2.5 {
                        return;
                    }

                    if let Some(model) = imp.model.borrow().as_ref().cloned() {
                        imp.is_loading_messages.set(true);

                        utils::spawn(clone!(#[weak] obj, #[weak] model, async move {
                            if let Err(model::ChatHistoryError::Tdlib(e)) =
                                model.load_older_messages(40).await
                            {
                                log::warn!("Couldn't load more chat messages: {:?}", e);
                            }
                            obj.imp().is_loading_messages.set(false);
                        }));
                    }
                }
            }));

            adj.connect_upper_notify(clone!(#[weak] obj, move |adj| {
                let imp = obj.imp();
                let new_upper = adj.upper();
                let old_upper = imp.last_upper.replace(new_upper);

                if obj.sticky() || imp.is_auto_scrolling.get() {
                    let target = (new_upper - adj.page_size()).max(0.0);
                    adj.set_value(target);
                } else if old_upper > 0.0 && new_upper > old_upper && imp.is_loading_messages.get() {
                    adj.set_value(adj.value() + (new_upper - old_upper));
                }
            }));
        }

        fn dispose(&self) {
            self.obj().flush_view_messages();
            if let Some(chat) = self.obj().chat() {
                perform_chat_action(&chat, tdlib::functions::close_chat);
            }
        }
    }

    impl WidgetImpl for ChatHistory {
        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            let obj = self.obj();

            if obj.direction() == previous_direction {
                return;
            }

            if let Some(menu) = self.message_menu.get() {
                menu.set_halign(if obj.direction() == gtk::TextDirection::Rtl {
                    gtk::Align::End
                } else {
                    gtk::Align::Start
                });
            }
        }
    }

    impl BinImpl for ChatHistory {}
}

glib::wrapper! {
    pub(crate) struct ChatHistory(ObjectSubclass<imp::ChatHistory>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatHistory {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_expressions(&self) {
        let chat_expression = Self::this_expression("chat");

        // Chat title
        expressions::chat_display_name(&chat_expression).bind(
            &*self.imp().window_title,
            "title",
            Some(self),
        );
    }

    fn setup_list_factory(&self) {
        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            list_item.set_activatable(false);
            let row = ui::ChatHistoryRow::new();
            list_item.set_child(Some(&row));
        });

        factory.connect_bind(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            if let Some(row) = list_item
                .child()
                .and_downcast::<ui::ChatHistoryRow>()
            {
                row.set_item(list_item.item());
            }
        });

        factory.connect_unbind(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            if let Some(row) = list_item
                .child()
                .and_downcast::<ui::ChatHistoryRow>()
            {
                row.unbind();
            }
        });

        self.imp().list_view.set_factory(Some(&factory));
    }

    fn open_info_dialog(&self) {
        if let Some(chat) = self.chat() {
            ui::ChatInfoWindow::new(&self.parent_window(), &chat).present();
        }
    }

    fn setup_top_bars(&self) {
        let imp = self.imp();

        let search_bar = ui::ChatSearchBar::new();
        search_bar.connect_jump_to_message(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, message_id| {
                obj.jump_to_message(message_id);
            }
        ));
        search_bar
            .search_bar()
            .bind_property("search-mode-enabled", &*imp.search_button, "active")
            .bidirectional()
            .sync_create()
            .build();
        imp.top_bars_box.append(&search_bar);
        let _ = imp.search_bar.set(search_bar);

        let pinned_bar = ui::PinnedMessageBar::new();
        pinned_bar.connect_jump_to_message(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, message_id| {
                obj.jump_to_message(message_id);
            }
        ));
        imp.top_bars_box.append(&pinned_bar);
        let _ = imp.pinned_bar.set(pinned_bar);

        let forum_topics_bar = ui::ForumTopicsBar::new();
        forum_topics_bar.connect_topic_selected(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, topic_id| {
                obj.set_active_topic(topic_id);
            }
        ));
        imp.top_bars_box.append(&forum_topics_bar);
        let _ = imp.forum_topics_bar.set(forum_topics_bar);
    }

    fn toggle_search(&self) {
        if let Some(search_bar) = self.imp().search_bar.get() {
            search_bar.toggle_search_mode();
        }
    }

    fn set_active_topic(&self, topic_id: Option<i32>) {
        let imp = self.imp();
        if imp.active_topic_id.get() == topic_id {
            return;
        }
        imp.active_topic_id.set(topic_id);
        let message_topic = ui::message_topic_from_id(topic_id);
        if let Some(bar) = imp.pinned_bar.get() {
            bar.set_topic_id(message_topic.clone());
        }
        if let Some(bar) = imp.search_bar.get() {
            bar.set_topic_id(message_topic.clone());
        }
        imp.chat_action_bar.set_topic_id(message_topic);

        if let Some(chat) = self.chat() {
            self.load_history_for_chat(&chat, topic_id);
        }
    }

    pub(crate) fn jump_to_message(&self, message_id: i64) {
        let imp = self.imp();
        if self.try_scroll_to_message_id(message_id) {
            return;
        }

        let Some(model) = imp.model.borrow().as_ref().cloned() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            model,
            async move {
                obj.imp().is_loading_messages.set(true);
                for _ in 0..5 {
                    match model.load_older_messages(50).await {
                        Ok(true) => {
                            if obj.try_scroll_to_message_id(message_id) {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                obj.imp().is_loading_messages.set(false);
            }
        ));
    }

    fn try_scroll_to_message_id(&self, message_id: i64) -> bool {
        let imp = self.imp();
        let Some(model) = imp.model.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(model_pos) = model.find_position_by_message_id(message_id) else {
            return false;
        };
        let model_len = model.n_items();
        if model_len == 0 {
            return false;
        }
        // In channels, `list_view_model` is `[sponsored..., model...]`, so after reversing,
        // `model[model_pos]` lands at `model_len - 1 - model_pos` regardless of sponsored count.
        let reversed_pos = model_len.saturating_sub(1).saturating_sub(model_pos);
        self.set_sticky(false);
        imp.list_view.scroll_to(
            reversed_pos,
            gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
            None,
        );
        true
    }

    fn load_history_for_chat(&self, chat: &model::Chat, topic_id: Option<i32>) {
        let imp = self.imp();
        let model = model::ChatHistoryModel::new_with_topic(chat, topic_id);

        // Request sponsored message, if needed
        let list_view_model: gio::ListModel = if topic_id.is_none()
            && matches!(chat.chat_type(), model::ChatType::Supergroup(supergroup) if supergroup.is_channel())
        {
            let list = gio::ListStore::new::<gio::ListModel>();
            let sponsored_message_list = gio::ListStore::new::<model::SponsoredMessage>();
            list.append(&sponsored_message_list);
            self.request_sponsored_message(chat, &sponsored_message_list);
            list.append(&model);
            gtk::FlattenListModel::new(Some(list)).upcast()
        } else {
            model.clone().upcast()
        };

        imp.last_upper.set(0.0);
        self.set_sticky(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            model,
            async move {
                let imp = obj.imp();

                imp.is_loading_messages.set(true);

                let scrollbar = imp.scrolled_window.vscrollbar();
                scrollbar.set_visible(false);

                for _ in 0..3 {
                    match model.load_older_messages(40).await {
                        Ok(can_load_more) => {
                            if !can_load_more {
                                break;
                            }
                            let adj = imp.list_view.vadjustment().unwrap();
                            if adj.upper() > adj.page_size() * 1.5 && model.n_items() >= 30 {
                                break;
                            }
                        }
                        Err(e) => {
                            log::warn!("Couldn't load initial history messages: {}", e);
                            break;
                        }
                    }
                }

                scrollbar.set_visible(true);

                imp.is_loading_messages.set(false);
                obj.set_sticky(true);
                obj.scroll_down();

                glib::idle_add_local_once(clone!(
                    #[weak]
                    obj,
                    move || {
                        if obj.sticky() {
                            obj.scroll_down();
                        }
                    }
                ));

                obj.flush_view_messages();
            }
        ));

        let reversed_model = reversed_list_model::ReversedListModel::new(&list_view_model);
        let selection = gtk::NoSelection::new(Some(reversed_model));
        imp.list_view.set_model(Some(&selection));

        imp.model.replace(Some(model));
    }

    async fn show_leave_chat_dialog(&self) {
        if let Some(chat) = self.chat() {
            let dialog = adw::MessageDialog::new(
                Some(&self.parent_window().unwrap()),
                Some(&gettext("Leave chat?")),
                Some(&gettext("Do you want to leave this chat?")),
            );
            dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
            dialog.set_default_response(Some("no"));
            dialog.set_close_response("no");
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

            if dialog.choose_future().await == "yes" {
                match tdlib::functions::leave_chat(chat.id(), chat.session_().client_().id()).await
                {
                    Ok(_) => {
                        // Unselect recently left chat
                        utils::ancestor::<_, ui::Sidebar>(self)
                            .set_selected_chat(Option::<model::Chat>::None);
                    }
                    Err(e) => log::warn!("Failed to leave chat: {:?}", e),
                }
            }
        }
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.root()?.downcast().ok()
    }

    fn request_sponsored_message(&self, chat: &model::Chat, list: &gio::ListStore) {
        utils::spawn(clone!(#[weak] chat, #[weak] list, async move {
            match model::SponsoredMessage::request(&chat).await {
                Ok(sponsored_message) => {
                    if let Some(sponsored_message) = sponsored_message {
                        list.append(&sponsored_message);
                    }
                }
                Err(e) => {
                    if e.code != 404 {
                        log::warn!("Failed to request a SponsoredMessage: {:?}", e);
                    }
                }
            }
        }));
    }

    pub(crate) fn add_to_viewed_message_ids(&self, message_id: i64) {
        let imp = self.imp();
        if imp.viewed_message_ids.borrow_mut().insert(message_id) {
            imp.viewed_message_ids_changed.set(true);
            self.schedule_view_messages();
        }
    }

    pub(crate) fn remove_from_viewed_message_ids(&self, message_id: i64) {
        let imp = self.imp();
        if imp.viewed_message_ids.borrow_mut().remove(&message_id) {
            imp.viewed_message_ids_changed.set(true);
        }
    }

    pub(crate) fn message_menu(&self) -> &gtk::PopoverMenu {
        self.imp().message_menu.get_or_init(|| {
            let menu = gtk::Builder::from_resource(
                "/app/drey/paper-plane/ui/session/content/message_menu.ui",
            )
            .object::<gtk::PopoverMenu>("menu")
            .unwrap();

            menu.set_halign(if self.direction() == gtk::TextDirection::Rtl {
                gtk::Align::End
            } else {
                gtk::Align::Start
            });

            menu
        })
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().chat_action_bar.handle_paste_action();
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if chat == old_chat.as_ref() {
            return;
        }

        let imp = self.imp();

        if let Some(chat) = old_chat {
            self.flush_view_messages();
            if let Some(handler) = imp.chat_handler.replace(None) {
                chat.disconnect(handler);
            }
            perform_chat_action(chat.as_ref(), tdlib::functions::close_chat);
        }

        if let Some(source_id) = imp.view_messages_timer.take() {
            source_id.remove();
        }
        imp.viewed_message_ids.borrow_mut().clear();
        imp.viewed_message_ids_changed.set(false);
        imp.active_topic_id.set(None);
        imp.chat_action_bar.set_topic_id(None);

        if let Some(bar) = imp.search_bar.get() {
            bar.set_topic_id(None);
            bar.set_chat(chat);
        }
        if let Some(bar) = imp.pinned_bar.get() {
            bar.set_topic_id(None);
            bar.set_chat(chat);
        }
        if let Some(bar) = imp.forum_topics_bar.get() {
            bar.set_chat(chat);
        }

        if let Some(chat) = chat {
            self.action_set_enabled(
                "chat-history.leave-chat",
                match chat.chat_type() {
                    model::ChatType::BasicGroup(data) => {
                        data.status().0 != tdlib::enums::ChatMemberStatus::Left
                    }
                    model::ChatType::Supergroup(data) => {
                        data.status().0 != tdlib::enums::ChatMemberStatus::Left
                    }
                    _ => false,
                },
            );

            self.load_history_for_chat(chat, None);

            perform_chat_action(chat, tdlib::functions::open_chat);
        }

        imp.chat.set(chat);
        self.notify("chat");
    }

    pub(crate) fn sticky(&self) -> bool {
        self.imp().sticky.get()
    }

    fn set_sticky(&self, sticky: bool) {
        if self.sticky() == sticky {
            return;
        }

        self.imp().sticky.set(sticky);
        self.notify("sticky");
    }

    fn scroll_down(&self) {
        let imp = self.imp();

        imp.is_auto_scrolling.set(true);

        if let Some(model) = imp.list_view.model() {
            let n = model.n_items();
            if n > 0 {
                imp.list_view
                    .scroll_to(n - 1, gtk::ListScrollFlags::NONE, None);
            }
        }

        if let Some(adj) = imp.list_view.vadjustment() {
            let target = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value(target);
            if adj.value() + adj.page_size() >= adj.upper() - 1.0 {
                imp.is_auto_scrolling.set(false);
                self.set_sticky(true);
            }
        }
    }

    pub(crate) fn schedule_view_messages(&self) {
        let imp = self.imp();
        if !imp.viewed_message_ids_changed.get() || imp.view_messages_timer.borrow().is_some() {
            return;
        }

        let source_id = glib::timeout_add_local_once(
            Duration::from_millis(400),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().view_messages_timer.replace(None);
                    obj.flush_view_messages();
                }
            ),
        );
        imp.view_messages_timer.replace(Some(source_id));
    }

    pub(crate) fn flush_view_messages(&self) {
        let imp = self.imp();
        if let Some(source_id) = imp.view_messages_timer.take() {
            source_id.remove();
        }

        if imp.viewed_message_ids_changed.replace(false) {
            let Some(chat) = self.chat() else {
                return;
            };
            let viewed_message_ids: Vec<i64> =
                imp.viewed_message_ids.borrow().iter().copied().collect();
            if viewed_message_ids.is_empty() {
                return;
            }

            let chat_id = chat.id();
            let client_id = chat.session_().client_().id();

            utils::spawn(async move {
                if let Err(e) = tdlib::functions::view_messages(
                    chat_id,
                    viewed_message_ids,
                    None,
                    true,
                    client_id,
                )
                .await
                {
                    log::warn!("Failed to mark messages as viewed: {e:?}");
                }
            });
        }
    }
}

fn perform_chat_action<F, Fut>(chat: &model::Chat, op: F)
where
    F: Fn(i64, i32) -> Fut + 'static,
    Fut: Future<Output = Result<(), tdlib::types::Error>>,
{
    utils::spawn(clone!(#[weak] chat, async move {
        if let Err(e) = op(chat.id(), chat.session_().client_().id()).await {
            log::warn!("Failed to perform chat action: {e:?}");
        }
    }));
}

mod reversed_list_model {
    use std::cell::RefCell;

    use gio::subclass::prelude::*;
    use glib::clone;
    use gtk::gio;
    use gtk::glib;
    use gtk::prelude::*;

    mod imp {
        use super::*;

        #[derive(Debug, Default)]
        pub(crate) struct ReversedListModel {
            pub(super) model: RefCell<Option<gio::ListModel>>,
            pub(super) signal_id: RefCell<Option<glib::SignalHandlerId>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for ReversedListModel {
            const NAME: &'static str = "PaplReversedListModel";
            type Type = super::ReversedListModel;
            type Interfaces = (gio::ListModel,);
        }

        impl ObjectImpl for ReversedListModel {
            fn dispose(&self) {
                if let (Some(model), Some(handler_id)) = (
                    self.model.borrow_mut().take(),
                    self.signal_id.borrow_mut().take(),
                ) {
                    model.disconnect(handler_id);
                }
            }
        }

        impl ListModelImpl for ReversedListModel {
            fn item_type(&self) -> glib::Type {
                self.model
                    .borrow()
                    .as_ref()
                    .map(|m| m.item_type())
                    .unwrap_or_else(glib::Object::static_type)
            }

            fn n_items(&self) -> u32 {
                self.model.borrow().as_ref().map_or(0, |m| m.n_items())
            }

            fn item(&self, position: u32) -> Option<glib::Object> {
                let model = self.model.borrow();
                let model = model.as_ref()?;
                let n = model.n_items();
                if position >= n {
                    return None;
                }
                model.item(n - 1 - position)
            }
        }
    }

    glib::wrapper! {
        pub(crate) struct ReversedListModel(ObjectSubclass<imp::ReversedListModel>)
            @implements gio::ListModel;
    }

    impl ReversedListModel {
        pub(crate) fn new(model: &impl IsA<gio::ListModel>) -> Self {
            let obj: Self = glib::Object::new();
            let model: gio::ListModel = model.clone().upcast();

            let handler_id = model.connect_items_changed(clone!(
                #[weak]
                obj,
                move |inner, position, removed, added| {
                    let new_len = inner.n_items();
                    let rev_pos = new_len.saturating_sub(position + added);
                    obj.items_changed(rev_pos, removed, added);
                }
            ));

            let imp = obj.imp();
            imp.model.replace(Some(model));
            imp.signal_id.replace(Some(handler_id));

            obj
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::RefCell;
        use std::rc::Rc;

        #[test]
        fn reversed_list_model_reverses_items_and_changes() {
            let store = gio::ListStore::new::<gio::SimpleAction>();
            store.append(&gio::SimpleAction::new("newest", None));
            store.append(&gio::SimpleAction::new("middle", None));
            store.append(&gio::SimpleAction::new("oldest", None));

            let reversed = ReversedListModel::new(&store);
            assert_eq!(reversed.n_items(), 3);
            assert_eq!(
                reversed
                    .item(0)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "oldest"
            );
            assert_eq!(
                reversed
                    .item(2)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "newest"
            );
            assert!(reversed.item(3).is_none());

            let events = Rc::new(RefCell::new(Vec::new()));
            let events_clone = events.clone();
            reversed.connect_items_changed(move |_, pos, rem, add| {
                events_clone.borrow_mut().push((pos, rem, add));
            });

            // Appending older items at the end of `store` prepends them at position 0 of `reversed`
            store.append(&gio::SimpleAction::new("even_older", None));
            assert_eq!(*events.borrow(), vec![(0, 0, 1)]);
            assert_eq!(
                reversed
                    .item(0)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "even_older"
            );

            // Inserting a brand-new message at position 0 of `store` appends at the end of `reversed`
            store.insert(0, &gio::SimpleAction::new("brand_new", None));
            assert_eq!(*events.borrow(), vec![(0, 0, 1), (4, 0, 1)]);
            assert_eq!(
                reversed
                    .item(4)
                    .and_downcast::<gio::SimpleAction>()
                    .unwrap()
                    .name(),
                "brand_new"
            );
        }
    }
}
