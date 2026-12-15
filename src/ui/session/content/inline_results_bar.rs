//! Inline bot (`@bot query`) results panel.
//!
//! [`InlineResultsBar`] sits right above the `ChatActionBar`. The action bar feeds it
//! the raw entry text through [`InlineResultsBar::on_input_text_changed`]; the bar parses
//! `@botusername query`, resolves the bot (cached), debounces
//! `getInlineQueryResults`, and shows the results either as a virtualized media grid
//! (`gtk::GridView`) or as a virtualized article list (`gtk::ListView`), with infinite
//! scroll driven by `next_offset`.
//!
//! The panel never blocks the main thread: thumbnails go through TDLib `downloadFile`
//! and the shared, memory-bounded `texture_cache` (decoded on a worker thread).

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;

use self::cells::{build_grid_factory, build_list_factory};
use self::model::{parse_inline_query, BotInfo, PagingState};
use crate::model as app_model;
use crate::utils;

mod cells;
mod model;
mod query;

/// Debounce between the last keystroke and the `getInlineQueryResults` request.
const DEBOUNCE_MS: u64 = 280;
/// Maximum height of the results panel (in pixels) before it starts scrolling.
const PANEL_MAX_HEIGHT: i32 = 240;

/// Action attached to the optional header button of an `InlineQueryResults` page.
#[derive(Clone, Debug, PartialEq, Eq)]
enum HeaderAction {
    StartBot(String),
    WebApp(String),
}

type QueryKey = (String, String);

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct InlineResultsBar {
        pub(super) chat: glib::WeakRef<app_model::Chat>,
        pub(super) topic: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) reply_to: Cell<Option<i64>>,

        /// `(client_id, lowercase username) -> bot`; `None` caches "not an inline bot".
        pub(super) bot_cache: RefCell<HashMap<(i32, String), Option<BotInfo>>>,
        pub(super) active_bot: RefCell<Option<BotInfo>>,
        pub(super) active_key: RefCell<Option<QueryKey>>,
        pub(super) paging: RefCell<PagingState>,
        pub(super) header_action: RefCell<Option<HeaderAction>>,
        pub(super) sending: Cell<bool>,

        pub(super) store: OnceCell<gio::ListStore>,
        pub(super) selection: OnceCell<gtk::NoSelection>,

        pub(super) revealer: gtk::Revealer,
        pub(super) content: gtk::Box,
        pub(super) header_button: gtk::Button,
        pub(super) scrolled_grid: gtk::ScrolledWindow,
        pub(super) scrolled_list: gtk::ScrolledWindow,
        pub(super) grid_view: OnceCell<gtk::GridView>,
        pub(super) list_view: OnceCell<gtk::ListView>,
        pub(super) status_box: gtk::Box,
        pub(super) spinner: adw::Spinner,
        pub(super) status_label: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InlineResultsBar {
        const NAME: &'static str = "PaplInlineResultsBar";
        type Type = super::InlineResultsBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for InlineResultsBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // An inline result was sent; the action bar should clear its entry/reply.
                    Signal::builder("result-sent").build(),
                    // The header button asked to open the bot chat: `(chat_id)`.
                    Signal::builder("open-bot-chat")
                        .param_types([i64::static_type()])
                        .build(),
                    // The header button asked to open a Web App: `(bot_user_id, url)`.
                    Signal::builder("web-app-requested")
                        .param_types([i64::static_type(), String::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }
    }

    impl WidgetImpl for InlineResultsBar {}
    impl BinImpl for InlineResultsBar {}
}

glib::wrapper! {
    pub(crate) struct InlineResultsBar(ObjectSubclass<imp::InlineResultsBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for InlineResultsBar {
    fn default() -> Self {
        Self::new()
    }
}

impl InlineResultsBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(super) fn session(&self) -> Option<app_model::ClientStateSession> {
        self.imp().chat.upgrade().map(|chat| chat.session_())
    }

    // ----- public API ---------------------------------------------------------------

    pub(crate) fn set_chat(&self, chat: Option<&app_model::Chat>) {
        let imp = self.imp();
        if imp.chat.upgrade().as_ref() == chat {
            return;
        }
        imp.chat.set(chat);
        imp.sending.set(false);
        self.dismiss();
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        self.imp().topic.replace(topic_id);
    }

    pub(crate) fn set_reply_to_message_id(&self, reply_to: Option<i64>) {
        self.imp().reply_to.set(reply_to.filter(|id| *id != 0));
    }

    /// Whether the panel is currently shown (lets the host decide if Escape is consumed).
    pub(crate) fn is_revealed(&self) -> bool {
        self.imp().revealer.reveals_child()
    }

    /// Feeds the raw text of the message entry. Cheap when the text is not an inline query.
    pub(crate) fn on_input_text_changed(&self, text: &str) {
        let imp = self.imp();

        let Some((username, query)) = parse_inline_query(text) else {
            self.dismiss();
            return;
        };
        if imp.chat.upgrade().is_none() {
            return;
        }

        let key: QueryKey = (username.to_ascii_lowercase(), query.to_owned());
        if imp.active_key.borrow().as_ref() == Some(&key) {
            return;
        }
        imp.active_key.replace(Some(key.clone()));

        let generation = {
            let mut paging = imp.paging.borrow_mut();
            let generation = paging.reset();
            paging.loading = true;
            generation
        };

        let (username, query) = key;
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                glib::timeout_future(Duration::from_millis(DEBOUNCE_MS)).await;
                if !obj.imp().paging.borrow().is_current(generation) {
                    return;
                }
                obj.run_query(generation, username, query, String::new())
                    .await;
            }
        ));
    }

    /// Hides the panel and cancels every pending request (Escape / chat switch / text cleared).
    pub(crate) fn dismiss(&self) {
        let imp = self.imp();
        let has_items = imp.store.get().is_some_and(|s| s.n_items() > 0);
        // Called on every keystroke of ordinary text: bail out when there is nothing to undo.
        if imp.active_key.borrow().is_none() && !imp.revealer.reveals_child() && !has_items {
            return;
        }
        imp.active_key.replace(None);
        imp.paging.borrow_mut().reset();
        if imp.revealer.reveals_child() {
            imp.revealer.set_reveal_child(false);
        } else {
            self.clear_results();
        }
    }

    pub(crate) fn connect_result_sent<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("result-sent", true, move |values| {
            if let Ok(obj) = values[0].get::<Self>() {
                f(&obj);
            }
            None
        })
    }

    pub(crate) fn connect_open_bot_chat<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("open-bot-chat", true, move |values| {
            if let (Ok(obj), Ok(chat_id)) = (values[0].get::<Self>(), values[1].get::<i64>()) {
                f(&obj, chat_id);
            }
            None
        })
    }

    pub(crate) fn connect_web_app_requested<F: Fn(&Self, i64, String) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("web-app-requested", true, move |values| {
            if let (Ok(obj), Ok(bot_user_id), Ok(url)) = (
                values[0].get::<Self>(),
                values[1].get::<i64>(),
                values[2].get::<String>(),
            ) {
                f(&obj, bot_user_id, url);
            }
            None
        })
    }

    // ----- UI construction ----------------------------------------------------------

    fn build_ui(&self) {
        let imp = self.imp();

        self.add_css_class("inline-results-bar");

        imp.revealer
            .set_transition_type(gtk::RevealerTransitionType::SlideUp);
        imp.revealer.set_transition_duration(160);
        imp.revealer.set_reveal_child(false);
        imp.revealer
            .connect_child_revealed_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |revealer| {
                    if !revealer.reveals_child() && !revealer.is_child_revealed() {
                        obj.clear_results();
                    }
                }
            ));

        // Header button (`InlineQueryResults.button`).
        imp.header_button.add_css_class("flat");
        imp.header_button.set_margin_start(6);
        imp.header_button.set_margin_end(6);
        imp.header_button.set_margin_top(6);
        imp.header_button.set_visible(false);
        imp.header_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.on_header_button_clicked()
        ));

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));

        // Virtualized media grid.
        let grid_factory = build_grid_factory(self);
        let grid_view = gtk::GridView::builder()
            .factory(&grid_factory)
            .min_columns(2)
            .max_columns(12)
            .single_click_activate(true)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        grid_view.add_css_class("navigation-sidebar");
        grid_view.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, pos| obj.activate_item(pos as usize)
        ));

        imp.scrolled_grid
            .set_hscrollbar_policy(gtk::PolicyType::Never);
        imp.scrolled_grid.set_propagate_natural_height(true);
        imp.scrolled_grid.set_max_content_height(PANEL_MAX_HEIGHT);
        imp.scrolled_grid.set_child(Some(&grid_view));
        imp.scrolled_grid.set_visible(false);
        self.wire_infinite_scroll(&imp.scrolled_grid);

        // Virtualized article list.
        let list_factory = build_list_factory(self);
        let list_view = gtk::ListView::builder()
            .factory(&list_factory)
            .single_click_activate(true)
            .build();
        list_view.add_css_class("navigation-sidebar");
        list_view.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, pos| obj.activate_item(pos as usize)
        ));

        imp.scrolled_list
            .set_hscrollbar_policy(gtk::PolicyType::Never);
        imp.scrolled_list.set_propagate_natural_height(true);
        imp.scrolled_list.set_max_content_height(PANEL_MAX_HEIGHT);
        imp.scrolled_list.set_child(Some(&list_view));
        imp.scrolled_list.set_visible(false);
        self.wire_infinite_scroll(&imp.scrolled_list);

        // Loading spinner + empty state.
        imp.spinner.set_size_request(28, 28);
        imp.spinner.set_halign(gtk::Align::Center);
        imp.spinner.set_visible(false);
        imp.status_label.add_css_class("dim-label");
        imp.status_label.set_wrap(true);
        imp.status_label.set_justify(gtk::Justification::Center);
        imp.status_label.set_visible(false);
        imp.status_box.set_orientation(gtk::Orientation::Vertical);
        imp.status_box.set_spacing(6);
        imp.status_box.set_margin_top(10);
        imp.status_box.set_margin_bottom(10);
        imp.status_box.set_margin_start(12);
        imp.status_box.set_margin_end(12);
        imp.status_box.append(&imp.spinner);
        imp.status_box.append(&imp.status_label);

        imp.content.set_orientation(gtk::Orientation::Vertical);
        imp.content.append(&imp.header_button);
        imp.content.append(&imp.scrolled_grid);
        imp.content.append(&imp.scrolled_list);
        imp.content.append(&imp.status_box);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.add_css_class("background");
        outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        outer.append(&imp.content);

        imp.revealer.set_child(Some(&outer));
        self.set_child(Some(&imp.revealer));

        let _ = imp.store.set(store);
        let _ = imp.selection.set(selection);
        let _ = imp.grid_view.set(grid_view);
        let _ = imp.list_view.set(list_view);
    }

    fn wire_infinite_scroll(&self, scrolled: &gtk::ScrolledWindow) {
        scrolled.connect_edge_reached(clone!(
            #[weak(rename_to = obj)]
            self,
            move |sw, position| {
                if sw.is_visible() && position == gtk::PositionType::Bottom {
                    obj.load_more();
                }
            }
        ));
        scrolled.vadjustment().connect_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            scrolled,
            move |adj| {
                if scrolled.is_visible() && adj.upper() <= adj.page_size() + 1.0 {
                    obj.load_more();
                }
            }
        ));
    }

    // ----- display helpers ----------------------------------------------------------

    pub(super) fn clear_results(&self) {
        let imp = self.imp();
        if let Some(store) = imp.store.get() {
            store.remove_all();
        }
        if let Some(grid_view) = imp.grid_view.get() {
            grid_view.set_model(None::<&gtk::SelectionModel>);
        }
        if let Some(list_view) = imp.list_view.get() {
            list_view.set_model(None::<&gtk::SelectionModel>);
        }
        imp.scrolled_grid.set_visible(false);
        imp.scrolled_list.set_visible(false);
        imp.header_button.set_visible(false);
        imp.header_action.replace(None);
        imp.content.set_opacity(1.0);
        self.update_status();
    }

    pub(super) fn update_status(&self) {
        let imp = self.imp();
        let (loading, count) = {
            let paging = imp.paging.borrow();
            (paging.loading, paging.count)
        };
        let shown = imp.store.get().map(|s| s.n_items() as usize).unwrap_or(0);
        let has_button = imp.header_button.is_visible();

        imp.spinner.set_visible(loading);
        // Old results stay on screen (dimmed) while the first page of a new query loads.
        imp.content
            .set_opacity(if loading && count == 0 && shown > 0 {
                0.5
            } else {
                1.0
            });

        let show_empty = !loading && shown == 0 && !has_button && self.is_revealed();
        if show_empty {
            let placeholder = imp
                .active_bot
                .borrow()
                .as_ref()
                .map(|bot| bot.placeholder.clone())
                .unwrap_or_default();
            let query_is_empty = imp
                .active_key
                .borrow()
                .as_ref()
                .is_some_and(|(_, query)| query.trim().is_empty());
            imp.status_label
                .set_label(&if query_is_empty && !placeholder.is_empty() {
                    placeholder
                } else {
                    gettext("No results")
                });
        }
        imp.status_label.set_visible(show_empty);
    }
}
