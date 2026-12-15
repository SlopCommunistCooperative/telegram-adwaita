use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::config;
use crate::model;
use crate::strings;
use crate::services::texture_cache;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::ui;
use crate::utils;
use crate::Application;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/window.ui")]
    pub(crate) struct Window {
        pub(super) settings: utils::AppSettings,
        pub(super) notifier: OnceCell<Rc<Notifier>>,
        #[template_child]
        pub(super) client_manager_view: TemplateChild<ui::ClientManagerView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "PaplWindow";
        type Type = super::Window;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Window {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            obj.client_manager_view()
                .client_manager()
                .connect_update_notification_group(clone!(
                    #[weak]
                    obj,
                    move |_, notification_group, session| {
                        obj.handle_notifications(notification_group, session);
                    }
                ));

            // Devel profile
            if config::PROFILE == "Devel" {
                obj.add_css_class("devel");
            }

            // Load latest window state
            obj.load_window_size();

            // Clear keyboard focus indicator on any mouse/touch pointer press so Adwaita
            // focus rings only appear when navigating with Tab / arrow keys.
            let pointer_click = gtk::GestureClick::builder()
                .button(0)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            pointer_click.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    if gtk::prelude::GtkWindowExt::gets_focus_visible(&obj) {
                        gtk::prelude::GtkWindowExt::set_focus_visible(&obj, false);
                    }
                }
            ));
            obj.add_controller(pointer_click);
        }
    }

    impl WidgetImpl for Window {}

    impl WindowImpl for Window {
        // Save window state on delete event
        fn close_request(&self) -> glib::Propagation {
            if let Err(err) = self.obj().save_window_size() {
                log::warn!("Failed to save window state, {err}");
            }

            // Pass close request on to the parent
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for Window {}
    impl AdwApplicationWindowImpl for Window {}

    #[gtk::template_callbacks]
    impl Window {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            if key == gdk::Key::w && modifier == gdk::ModifierType::CONTROL_MASK {
                self.obj().close();
            } else if matches!(key, gdk::Key::Tab | gdk::Key::ISO_Left_Tab) {
                gtk::prelude::GtkWindowExt::set_focus_visible(&*self.obj(), true);
            } else if matches!(
                key,
                gdk::Key::Up | gdk::Key::Down | gdk::Key::Left | gdk::Key::Right
            ) {
                let focus_widget = gtk::prelude::GtkWindowExt::focus(&*self.obj());
                let in_text_input = focus_widget.as_ref().is_some_and(|w| {
                    w.is::<gtk::TextView>() || w.is::<gtk::Editable>()
                });
                if !in_text_input {
                    gtk::prelude::GtkWindowExt::set_focus_visible(&*self.obj(), true);
                }
            }

            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_notify_is_active(&self) {
            self.obj().client_manager_view().set_active_client_online();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Window(ObjectSubclass<imp::Window>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl Window {
    pub(crate) fn new(app: &Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    pub(crate) fn select_chat(&self, client_id: ClientId, chat_id: ChatId) {
        self.client_manager_view().select_chat(client_id, chat_id);
    }

    pub(crate) fn client_manager_view(&self) -> &ui::ClientManagerView {
        &self.imp().client_manager_view
    }

    /// Marks a chat as read up to the given message (triggered by the
    /// "Mark as Read" desktop notification button without opening the chat).
    pub(crate) fn mark_chat_read(&self, client_id: ClientId, chat_id: ChatId, message_id: i64) {
        self.notifier()
            .withdraw(&chat_notification_id(client_id, chat_id));

        let chat = self
            .client_manager_view()
            .client_manager()
            .sessions()
            .into_iter()
            .find(|s| s.client_id() == client_id)
            .and_then(|s| s.try_chat(chat_id));

        utils::spawn(async move {
            let result = match chat {
                Some(chat) => chat.mark_messages_viewed(vec![message_id], true).await,
                None => {
                    model::Chat::mark_messages_viewed_for_client(
                        client_id,
                        chat_id,
                        vec![message_id],
                        true,
                    )
                    .await
                }
            };
            if let Err(e) = result {
                log::warn!("Failed to mark chat {chat_id} as read: {e:?}");
            }
        });
    }

    fn notifier(&self) -> Rc<Notifier> {
        self.imp()
            .notifier
            .get_or_init(|| {
                let send_window = self.downgrade();
                let withdraw_window = self.downgrade();
                Rc::new(Notifier::new(
                    move |id, notification| {
                        if let Some(app) = send_window.upgrade().and_then(|w| w.application()) {
                            app.send_notification(Some(id), notification);
                        }
                    },
                    move |id| {
                        if let Some(app) = withdraw_window.upgrade().and_then(|w| w.application())
                        {
                            app.withdraw_notification(id);
                        }
                    },
                ))
            })
            .clone()
    }

    fn handle_notifications(
        &self,
        notification_group: model::BoxedUpdateNotificationGroup,
        session: &model::ClientStateSession,
    ) {
        let settings = &self.imp().settings;
        let enabled = settings.boolean("notifications-enabled");
        let show_preview = settings.boolean("notifications-show-preview");
        handle_notification_group(
            notification_group.0,
            session,
            &self.notifier(),
            enabled,
            show_preview,
        );
    }

    pub(crate) fn save_window_size(&self) -> Result<(), glib::BoolError> {
        let imp = self.imp();

        let (width, height) = self.default_size();
        imp.settings.set_int("window-width", width)?;
        imp.settings.set_int("window-height", height)?;

        imp.settings
            .set_boolean("is-maximized", self.is_maximized())?;

        Ok(())
    }

    fn load_window_size(&self) {
        let imp = self.imp();

        let width = imp.settings.int("window-width");
        let height = imp.settings.int("window-height");
        self.set_default_size(width, height);

        let is_maximized = imp.settings.boolean("is-maximized");
        if is_maximized {
            self.maximize();
        }
    }
}

/// One notification id per chat so new messages replace the previous notification
/// instead of piling up in the desktop notification tray.
fn chat_notification_id(client_id: ClientId, chat_id: ChatId) -> String {
    format!("chat-{client_id}-{chat_id}")
}

type SendNotification = dyn Fn(&str, &gio::Notification);

/// Tracks the currently displayed notification per chat so late-loaded avatars
/// never resurrect an older or already-withdrawn notification.
pub(crate) struct Notifier {
    send: Box<SendNotification>,
    withdraw: Box<dyn Fn(&str)>,
    shown: RefCell<HashMap<String, gio::Notification>>,
}

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notifier")
            .field("shown", &self.shown.borrow().keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Notifier {
    pub(crate) fn new(
        send: impl Fn(&str, &gio::Notification) + 'static,
        withdraw: impl Fn(&str) + 'static,
    ) -> Self {
        Self {
            send: Box::new(send),
            withdraw: Box::new(withdraw),
            shown: Default::default(),
        }
    }

    fn show(&self, id: &str, notification: &gio::Notification) {
        self.shown
            .borrow_mut()
            .insert(id.to_owned(), notification.clone());
        (self.send)(id, notification);
    }

    fn update(&self, id: &str, notification: &gio::Notification) {
        if self.shown.borrow().get(id) == Some(notification) {
            (self.send)(id, notification);
        }
    }

    fn withdraw(&self, id: &str) {
        self.shown.borrow_mut().remove(id);
        (self.withdraw)(id);
    }
}

const NOTIFICATION_EXCERPT_MAX_CHARS: usize = 200;
const NOTIFICATION_AVATAR_MAX_SIZE: u32 = 160;

/// Extracts the first non-empty paragraph of a message, truncated cleanly at a
/// word boundary to `NOTIFICATION_EXCERPT_MAX_CHARS`.
fn notification_excerpt(text: &str) -> String {
    let text = text.trim();
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(paragraph) = lines.next() else {
        return String::new();
    };
    let mut truncated = lines.next().is_some();

    let mut excerpt = paragraph.to_owned();
    if let Some((cut, _)) = paragraph.char_indices().nth(NOTIFICATION_EXCERPT_MAX_CHARS) {
        let head = &paragraph[..cut];
        let end = head.rfind(char::is_whitespace).unwrap_or(cut);
        excerpt = head[..end].trim_end().to_owned();
        truncated = true;
    }

    if truncated {
        excerpt.push('…');
    }
    excerpt
}

fn notification_text(
    chat: &model::Chat,
    notification_type: tdlib::enums::NotificationType,
    show_preview: bool,
) -> Option<(String, String)> {
    match notification_type {
        tdlib::enums::NotificationType::NewMessage(data) => {
            let body = if show_preview {
                let message = model::Message::new(chat, data.message);
                let mut body = notification_excerpt(&strings::message_content(&message));

                if matches!(chat.chat_type(), model::ChatType::BasicGroup(_))
                    || matches!(chat.chat_type(), model::ChatType::Supergroup(s) if !s.is_channel())
                {
                    let sender_name = strings::message_sender(&message.sender(), true);
                    body.insert_str(0, &(sender_name + ": "));
                }

                body
            } else {
                gettext("New message")
            };

            Some((chat.title(), body))
        }
        tdlib::enums::NotificationType::NewCall(_) => {
            Some((chat.title(), gettext("Incoming call")))
        }
        _ => None,
    }
}

fn handle_notification_group(
    notification_group: tdlib::types::UpdateNotificationGroup,
    session: &model::ClientStateSession,
    notifier: &Rc<Notifier>,
    enabled: bool,
    show_preview: bool,
) {
    // Withdraw any legacy per-message notifications.
    for notification_id in &notification_group.removed_notification_ids {
        (notifier.withdraw)(&notification_id.to_string());
    }

    let Some(chat) = session.try_chat(notification_group.chat_id) else {
        return;
    };

    let client_id = session.client_id();
    if client_id == 0 || session.client().is_none() {
        return;
    }
    let id = chat_notification_id(client_id, chat.id());

    if notification_group.total_count == 0 {
        notifier.withdraw(&id);
        return;
    }

    if !enabled {
        return;
    }

    let Some(latest) = notification_group.added_notifications.into_iter().last() else {
        return;
    };
    let message_id = match &latest.r#type {
        tdlib::enums::NotificationType::NewMessage(data) => Some(data.message.id),
        _ => None,
    };
    let Some((title, body)) = notification_text(&chat, latest.r#type, show_preview) else {
        return;
    };
    let title = if notification_group.total_count > 1 {
        format!("{title} ({})", notification_group.total_count)
    } else {
        title
    };

    let notification = gio::Notification::new(&title);
    notification.set_body(Some(&body));
    let chat_target = (client_id, chat.id()).to_variant();
    notification.set_default_action_and_target_value("app.select-chat", Some(&chat_target));
    if let Some(message_id) = message_id {
        notification.add_button_with_target_value(
            &gettext("Mark as Read"),
            "app.mark-chat-read",
            Some(&(client_id, chat.id(), message_id).to_variant()),
        );
    }
    notification.add_button_with_target_value(
        &gettext("Open"),
        "app.select-chat",
        Some(&chat_target),
    );

    let Some(avatar) = chat.avatar() else {
        notifier.show(&id, &notification);
        return;
    };

    let avatar_file = &avatar.0;
    let file_id = avatar_file.id;
    if avatar_file.local.is_downloading_completed && !avatar_file.local.path.is_empty() {
        if let Some(texture) = texture_cache::get_cached_file(file_id, NOTIFICATION_AVATAR_MAX_SIZE)
        {
            notification.set_icon(&texture);
            notifier.show(&id, &notification);
        } else {
            notifier.show(&id, &notification);

            let path = avatar_file.local.path.clone();
            let notifier = Rc::clone(notifier);
            utils::spawn(async move {
                if let Some(texture) =
                    texture_cache::load_file_texture(file_id, path.clone(), NOTIFICATION_AVATAR_MAX_SIZE)
                        .await
                {
                    notification.set_icon(&texture);
                    notifier.update(&id, &notification);
                } else {
                    log::warn!("Failed to load notification avatar texture {path}");
                }
            });
        }
    } else {
        notifier.show(&id, &notification);

        let notifier = Rc::clone(notifier);
        utils::spawn(clone!(
            #[weak]
            session,
            async move {
                match session.download_file(file_id).await {
                    Ok(file) if !file.local.path.is_empty() => {
                        if let Some(texture) = texture_cache::load_file_texture(
                            file.id,
                            file.local.path.clone(),
                            NOTIFICATION_AVATAR_MAX_SIZE,
                        )
                        .await
                        {
                            notification.set_icon(&texture);
                            notifier.update(&id, &notification);
                        } else {
                            log::warn!(
                                "Failed to load notification avatar texture {}",
                                file.local.path
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        log::warn!("Failed to download notification avatar: {e:?}");
                    }
                }
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_excerpt_truncates_multiline_and_long_paragraphs() {
        assert_eq!(notification_excerpt("Hello world"), "Hello world");
        assert_eq!(notification_excerpt("First line\n\nSecond line"), "First line…");
        let long = format!("{} end", "word ".repeat(60));
        let excerpt = notification_excerpt(&long);
        assert!(excerpt.ends_with('…'));
        assert!(excerpt.chars().count() <= NOTIFICATION_EXCERPT_MAX_CHARS + 1);
    }

    #[test]
    fn notifier_ignores_stale_avatar_updates_after_withdraw_or_replace() {
        let events: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let send_events = Rc::clone(&events);
        let withdraw_events = Rc::clone(&events);
        let notifier = Notifier::new(
            move |id, _| send_events.borrow_mut().push(format!("send:{id}")),
            move |id| withdraw_events.borrow_mut().push(format!("withdraw:{id}")),
        );

        let n1 = gio::Notification::new("First");
        let n2 = gio::Notification::new("Second");
        notifier.show("chat-1-2", &n1);
        notifier.show("chat-1-2", &n2);
        // Stale update for n1 must be ignored.
        notifier.update("chat-1-2", &n1);
        // Update for current n2 goes through.
        notifier.update("chat-1-2", &n2);
        notifier.withdraw("chat-1-2");
        // Update after withdraw must be ignored.
        notifier.update("chat-1-2", &n2);

        assert_eq!(
            *events.borrow(),
            vec![
                "send:chat-1-2",
                "send:chat-1-2",
                "send:chat-1-2",
                "withdraw:chat-1-2",
            ]
        );
    }
}
