use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForwardDialog {
        pub(super) from_chat: glib::WeakRef<model::Chat>,
        pub(super) message_ids: RefCell<Vec<i64>>,
        pub(super) is_forwarding: Cell<bool>,
        pub(super) toast_overlay: OnceCell<adw::ToastOverlay>,
        pub(super) window_title: OnceCell<adw::WindowTitle>,
        pub(super) search_entry: OnceCell<gtk::SearchEntry>,
        pub(super) filter: OnceCell<gtk::CustomFilter>,
        pub(super) list_view: OnceCell<gtk::ListView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForwardDialog {
        const NAME: &'static str = "PaplForwardDialog";
        type Type = super::ForwardDialog;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for ForwardDialog {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("forwarded")
                    .param_types([model::Chat::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }
    }

    impl WidgetImpl for ForwardDialog {}
    impl AdwDialogImpl for ForwardDialog {}
}

glib::wrapper! {
    pub(crate) struct ForwardDialog(ObjectSubclass<imp::ForwardDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ForwardDialog {
    #[allow(dead_code)]
    pub(crate) fn new(from_chat: &model::Chat, message_id: i64) -> Self {
        Self::new_multiple(from_chat, vec![message_id])
    }

    pub(crate) fn new_multiple(from_chat: &model::Chat, message_ids: Vec<i64>) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();

        let message_ids = normalize_forward_message_ids(message_ids);
        let (title, subtitle) = format_forward_title(message_ids.len());
        obj.set_title(&title);
        if let Some(window_title) = imp.window_title.get() {
            window_title.set_title(&title);
            window_title.set_subtitle(&subtitle);
        }

        imp.from_chat.set(Some(from_chat));
        *imp.message_ids.borrow_mut() = message_ids;
        obj.bind_chat_list(&from_chat.session_());

        obj
    }

    fn build_ui(&self) {
        let imp = self.imp();

        self.set_title(&gettext("Forward Message"));
        self.set_content_width(400);
        self.set_content_height(520);

        let toast_overlay = adw::ToastOverlay::new();
        let toolbar_view = adw::ToolbarView::new();

        let header_bar = adw::HeaderBar::new();
        let window_title = adw::WindowTitle::new(&gettext("Forward Message"), "");
        header_bar.set_title_widget(Some(&window_title));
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

        let filter = gtk::CustomFilter::new(clone!(
            #[weak]
            search_entry,
            #[upgrade_or]
            true,
            move |obj| {
                let query = search_entry.text().trim().to_lowercase();
                if query.is_empty() {
                    return true;
                }
                let Some(item) = obj.downcast_ref::<model::ChatListItem>() else {
                    return false;
                };
                let Some(chat) = item.chat() else {
                    return false;
                };
                let display_name = chat_display_title(&chat).to_lowercase();
                display_name.contains(&query)
            }
        ));

        search_entry.connect_search_changed(clone!(
            #[weak]
            filter,
            move |_| {
                filter.changed(gtk::FilterChange::Different);
            }
        ));

        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, list_item| {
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

            let avatar = ui::Avatar::new();
            avatar.set_size(36);

            let label = gtk::Label::builder()
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .single_line_mode(true)
                .build();

            row.append(&avatar);
            row.append(&label);
            list_item.set_child(Some(&row));
        });

        factory.connect_bind(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            let Some(item) = list_item.item().and_downcast::<model::ChatListItem>() else {
                return;
            };
            let Some(chat) = item.chat() else {
                return;
            };
            let Some(row) = list_item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            if let Some(avatar) = row.first_child().and_downcast::<ui::Avatar>() {
                avatar.set_item(Some(chat.clone().upcast()));
                if chat.is_own_chat() {
                    avatar.set_custom_text(Some(&gettext("Saved Messages")));
                } else {
                    avatar.set_custom_text(None);
                }
            }
            if let Some(label) = row.last_child().and_downcast::<gtk::Label>() {
                label.set_text(&chat_display_title(&chat));
            }
        });

        factory.connect_unbind(|_, list_item| {
            let list_item = list_item
                .downcast_ref::<gtk::ListItem>()
                .expect("Needs to be a GtkListItem");
            if let Some(row) = list_item.child().and_downcast::<gtk::Box>() {
                if let Some(avatar) = row.first_child().and_downcast::<ui::Avatar>() {
                    avatar.set_item(None::<glib::Object>);
                }
            }
        });

        let list_view = gtk::ListView::builder()
            .factory(&factory)
            .single_click_activate(true)
            .css_classes(["navigation-sidebar"])
            .build();

        list_view.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |lv, pos| {
                let Some(model) = lv.model() else {
                    return;
                };
                let Some(item) = model.item(pos).and_downcast::<model::ChatListItem>() else {
                    return;
                };
                if let Some(target_chat) = item.chat() {
                    obj.forward_to_chat(target_chat);
                }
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

        imp.toast_overlay.set(toast_overlay).unwrap();
        imp.window_title.set(window_title).unwrap();
        imp.search_entry.set(search_entry).unwrap();
        imp.filter.set(filter).unwrap();
        imp.list_view.set(list_view).unwrap();
    }

    fn bind_chat_list(&self, session: &model::ClientStateSession) {
        let imp = self.imp();
        let lists = gio::ListStore::new::<gio::ListModel>();
        lists.append(&session.main_chat_list());
        lists.append(&session.archive_chat_list());

        let flattened = gtk::FlattenListModel::new(Some(lists));
        let filter_model = gtk::FilterListModel::new(
            Some(flattened),
            imp.filter.get().cloned(),
        );
        let selection = gtk::NoSelection::new(Some(filter_model));

        if let Some(list_view) = imp.list_view.get() {
            list_view.set_model(Some(&selection));
        }
        if let Some(search_entry) = imp.search_entry.get() {
            search_entry.grab_focus();
        }
    }

    fn forward_to_chat(&self, target_chat: model::Chat) {
        let imp = self.imp();
        if imp.is_forwarding.replace(true) {
            return;
        }

        let Some(from_chat) = imp.from_chat.upgrade() else {
            imp.is_forwarding.set(false);
            return;
        };
        let message_ids = normalize_forward_message_ids(imp.message_ids.borrow().clone());
        if message_ids.is_empty() {
            imp.is_forwarding.set(false);
            self.close();
            return;
        }

        let from_chat_id = from_chat.id();
        let target_chat_id = target_chat.id();
        let client_id = from_chat.session_().client_().id();

        if let Some(lv) = imp.list_view.get() {
            lv.set_sensitive(false);
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            target_chat,
            async move {
                let result = tdlib::functions::forward_messages(
                    target_chat_id,
                    None,
                    from_chat_id,
                    message_ids,
                    None,
                    false,
                    false,
                    client_id,
                )
                .await;

                let imp = obj.imp();
                imp.is_forwarding.set(false);
                if let Some(lv) = imp.list_view.get() {
                    lv.set_sensitive(true);
                }

                match result {
                    Ok(_) => {
                        obj.emit_by_name::<()>("forwarded", &[&target_chat]);
                        obj.close();
                    }
                    Err(e) => {
                        log::warn!("Failed to forward message(s): {e:?}");
                        if let Some(overlay) = imp.toast_overlay.get() {
                            overlay.add_toast(
                                adw::Toast::builder()
                                    .title(gettext_f(
                                        "Failed to forward: {error}",
                                        &[("error", &e.message)],
                                    ))
                                    .timeout(3)
                                    .priority(adw::ToastPriority::High)
                                    .build(),
                            );
                        }
                    }
                }
            }
        ));
    }

    pub(crate) fn connect_forwarded<F: Fn(&Self, model::Chat) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("forwarded", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let target_chat = values[1].get::<model::Chat>().unwrap();
            f(&obj, target_chat);
            None
        })
    }
}

fn chat_display_title(chat: &model::Chat) -> String {
    if chat.is_own_chat() {
        gettext("Saved Messages")
    } else {
        chat.title()
    }
}

/// Fetches the public/private link for `message_id` in `chat` via `get_message_link`,
/// copies it to the clipboard, and shows a toast on the nearest `adw::ToastOverlay`.
pub(crate) async fn copy_message_link(
    chat: &model::Chat,
    message_id: i64,
    widget: &impl IsA<gtk::Widget>,
) {
    let chat_id = chat.id();
    let client_id = chat.session_().client_().id();

    match tdlib::functions::get_message_link(chat_id, message_id, 0, false, false, client_id).await
    {
        Ok(tdlib::enums::MessageLink::MessageLink(msg_link)) => {
            widget.clipboard().set_text(&msg_link.link);
            show_toast_if_available(widget, &gettext("Message link copied to clipboard"));
        }
        Err(e) => {
            log::debug!("Failed to get message link (chat={chat_id}, msg={message_id}): {e:?}");
            show_toast_if_available(
                widget,
                &gettext_f("Could not copy link: {error}", &[("error", &e.message)]),
            );
        }
    }
}

fn show_toast_if_available(widget: &impl IsA<gtk::Widget>, title: &str) {
    if let Some(overlay) = widget
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
    {
        overlay.add_toast(
            adw::Toast::builder()
                .title(title)
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }
}

/// Sorts message IDs ascending (oldest-first, matching Telegram behavior) and removes duplicates.
pub(crate) fn normalize_forward_message_ids(mut message_ids: Vec<i64>) -> Vec<i64> {
    message_ids.sort_unstable();
    message_ids.dedup();
    message_ids
}

/// Formats the header `(title, subtitle)` for forwarding `count` messages.
pub(crate) fn format_forward_title(count: usize) -> (String, String) {
    if count > 1 {
        let title = ngettext_f(
            "Forward {count} message",
            "Forward {count} messages",
            count as u32,
            &[("count", &count.to_string())],
        );
        (title, gettext("Choose a chat"))
    } else {
        (gettext("Forward Message"), String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_forward_ids_sorts_ascending_and_dedups() {
        assert_eq!(normalize_forward_message_ids(vec![]), Vec::<i64>::new());
        assert_eq!(normalize_forward_message_ids(vec![42]), vec![42]);
        assert_eq!(
            normalize_forward_message_ids(vec![300, 100, 200, 100, 300]),
            vec![100, 200, 300]
        );
    }

    #[test]
    fn format_forward_title_handles_single_and_multiple() {
        let (title_one, sub_one) = format_forward_title(1);
        assert_eq!(title_one, "Forward Message");
        assert!(sub_one.is_empty());

        let (title_many, sub_many) = format_forward_title(4);
        assert_eq!(title_many, "Forward 4 messages");
        assert!(!sub_many.is_empty());
    }
}
