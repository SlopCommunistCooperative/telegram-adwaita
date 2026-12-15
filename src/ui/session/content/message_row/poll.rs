use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

#[derive(Debug)]
struct PollOptionRow {
    button: gtk::Button,
    status_icon: gtk::Image,
    text_label: gtk::Label,
    percent_label: gtk::Label,
    progress_bar: gtk::ProgressBar,
    option_index: Cell<i32>,
}

#[derive(Debug, Default)]
struct PollState {
    is_closed: bool,
    is_quiz: bool,
    allow_multiple: bool,
    chosen_ids: Vec<i32>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessagePoll {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) content_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) question_label: RefCell<Option<gtk::Label>>,
        pub(super) subtitle_label: RefCell<Option<gtk::Label>>,
        pub(super) options_box: RefCell<Option<gtk::Box>>,
        pub(super) option_pool: RefCell<Vec<PollOptionRow>>,
        pub(super) explanation_box: RefCell<Option<gtk::Box>>,
        pub(super) explanation_label: RefCell<Option<gtk::Label>>,
        pub(super) stop_button: RefCell<Option<gtk::Button>>,
        pub(super) poll_state: RefCell<PollState>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessagePoll {
        const NAME: &'static str = "PaplMessagePoll";
        type Type = super::MessagePoll;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagepoll");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for MessagePoll {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self.obj().set_message(&value.get::<model::Message>().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(old), Some(handler_id)) =
                (self.message.upgrade(), self.content_handler.take())
            {
                old.disconnect(handler_id);
            }
            self.option_pool.borrow_mut().clear();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessagePoll {}
    impl ui::MessageBaseImpl for MessagePoll {}
}

glib::wrapper! {
    pub(crate) struct MessagePoll(ObjectSubclass<imp::MessagePoll>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessagePoll {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.content_handler.take()) {
            old.disconnect(handler_id);
        }

        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.update_from_message(message, false);
        }

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |msg| {
                obj.update_poll(msg);
            }
        ));
        imp.content_handler.replace(Some(handler_id));

        self.update_poll(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessagePoll {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) =
            (imp.message.upgrade(), imp.content_handler.take())
        {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        if let Some(bubble) = imp.bubble.borrow().as_ref() {
            bubble.unbind();
        }
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let bubble: ui::MessageBubble = glib::Object::new();
        bubble.add_css_class("poll");
        bubble.set_parent(self);

        let poll_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .width_request(240)
            .build();

        let question_label = gtk::Label::builder()
            .use_markup(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        question_label.add_css_class("heading");

        let subtitle_label = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        subtitle_label.add_css_class("caption");
        subtitle_label.add_css_class("dim-label");

        let options_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();

        let explanation_icon = gtk::Image::builder()
            .icon_name("dialog-information-symbolic")
            .valign(gtk::Align::Start)
            .build();
        let explanation_label = gtk::Label::builder()
            .use_markup(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .hexpand(true)
            .build();
        explanation_label.add_css_class("caption");

        let explanation_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .margin_top(2)
            .build();
        explanation_box.append(&explanation_icon);
        explanation_box.append(&explanation_label);

        let stop_button = gtk::Button::builder()
            .label(gettext("Stop Poll"))
            .halign(gtk::Align::Start)
            .visible(false)
            .build();
        stop_button.add_css_class("flat");
        stop_button.add_css_class("destructive-action");
        stop_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_stop_poll_clicked();
            }
        ));

        poll_box.append(&question_label);
        poll_box.append(&subtitle_label);
        poll_box.append(&options_box);
        poll_box.append(&explanation_box);
        poll_box.append(&stop_button);

        bubble.set_prefix(Some(poll_box.upcast_ref()));

        imp.bubble.replace(Some(bubble));
        imp.question_label.replace(Some(question_label));
        imp.subtitle_label.replace(Some(subtitle_label));
        imp.options_box.replace(Some(options_box));
        imp.explanation_box.replace(Some(explanation_box));
        imp.explanation_label.replace(Some(explanation_label));
        imp.stop_button.replace(Some(stop_button));
    }

    fn update_poll(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessagePoll(data) = message.content().0 else {
            return;
        };
        let poll = data.poll;
        let imp = self.imp();

        let (question_markup, explanation_markup, option_markups) =
            message.poll_markups().unwrap_or_default();

        if let Some(q_label) = imp.question_label.borrow().clone() {
            q_label.set_markup(&question_markup);
        }

        let (is_quiz, allow_multiple, correct_option_id) = match poll.r#type {
            tdlib::enums::PollType::Regular(reg) => (false, reg.allow_multiple_answers, -1),
            tdlib::enums::PollType::Quiz(quiz) => (true, false, quiz.correct_option_id),
        };

        let mut subtitle_parts = Vec::new();
        match (poll.is_anonymous, is_quiz, allow_multiple) {
            (true, true, _) => subtitle_parts.push(gettext("Anonymous Quiz")),
            (false, true, _) => subtitle_parts.push(gettext("Quiz")),
            (true, false, true) => {
                subtitle_parts.push(gettext("Anonymous Poll · Multiple Answers"))
            }
            (true, false, false) => subtitle_parts.push(gettext("Anonymous Poll")),
            (false, false, true) => subtitle_parts.push(gettext("Poll · Multiple Answers")),
            (false, false, false) => subtitle_parts.push(gettext("Poll")),
        }
        if poll.is_closed {
            subtitle_parts.push(gettext("Closed"));
        }
        let subtitle_text = subtitle_parts.join(" · ");
        if let Some(sub_label) = imp.subtitle_label.borrow().clone() {
            sub_label.set_label(&subtitle_text);
        }

        let chosen_ids: Vec<i32> = poll
            .options
            .iter()
            .enumerate()
            .filter_map(|(i, opt)| opt.is_chosen.then_some(i as i32))
            .collect();
        let any_chosen = !chosen_ids.is_empty();
        let show_results = poll.is_closed || any_chosen;

        imp.poll_state.replace(PollState {
            is_closed: poll.is_closed,
            is_quiz,
            allow_multiple,
            chosen_ids,
        });

        self.ensure_option_pool(poll.options.len());

        let pool_len = imp.option_pool.borrow().len();
        for idx in 0..pool_len {
            let pool = imp.option_pool.borrow();
            let row = &pool[idx];
            let button = row.button.clone();
            let status_icon = row.status_icon.clone();
            let text_label = row.text_label.clone();
            let percent_label = row.percent_label.clone();
            let progress_bar = row.progress_bar.clone();

            if let Some(opt) = poll.options.get(idx) {
                row.option_index.set(idx as i32);
                let opt_markup = option_markups.get(idx).map(String::as_str).unwrap_or("");
                let opt_pct = opt.vote_percentage.clamp(0, 100);
                let is_chosen = opt.is_chosen;
                let is_being_chosen = opt.is_being_chosen;
                let is_correct = is_quiz && show_results && correct_option_id == idx as i32;
                let is_wrong =
                    is_quiz && show_results && is_chosen && correct_option_id >= 0 && !is_correct;
                drop(pool);

                text_label.set_markup(opt_markup);
                percent_label.set_label(&format!("{opt_pct}%"));
                percent_label.set_visible(show_results);

                progress_bar.set_fraction(opt_pct as f64 / 100.0);
                progress_bar.set_visible(show_results);

                if is_correct {
                    status_icon.set_icon_name(Some("tg-circle-check-filled-symbolic"));
                    status_icon.set_visible(true);
                } else if is_wrong {
                    status_icon.set_icon_name(Some("window-close-symbolic"));
                    status_icon.set_visible(true);
                } else if is_chosen || is_being_chosen {
                    status_icon.set_icon_name(Some("object-select-symbolic"));
                    status_icon.set_visible(true);
                } else {
                    status_icon.set_visible(false);
                }

                if is_chosen {
                    button.add_css_class("chosen");
                } else {
                    button.remove_css_class("chosen");
                }
                if is_correct {
                    button.add_css_class("correct");
                } else {
                    button.remove_css_class("correct");
                }
                if is_wrong {
                    button.add_css_class("wrong");
                } else {
                    button.remove_css_class("wrong");
                }

                let interactive = !poll.is_closed && !(is_quiz && any_chosen);
                button.set_sensitive(interactive);
                button.set_visible(true);
            } else {
                drop(pool);
                button.set_visible(false);
            }
        }

        let show_explanation = is_quiz && show_results && !explanation_markup.is_empty();
        if let Some(exp_label) = imp.explanation_label.borrow().clone() {
            exp_label.set_markup(&explanation_markup);
        }
        if let Some(exp_box) = imp.explanation_box.borrow().clone() {
            exp_box.set_visible(show_explanation);
        }

        if let Some(stop_btn) = imp.stop_button.borrow().clone() {
            let can_stop = !poll.is_closed
                && (message.is_outgoing() || message.can_be_edited_cached());
            stop_btn.set_visible(can_stop);
        }

        let footer = if poll.total_voter_count <= 0 {
            utils::escape(&gettext("No votes yet"))
        } else {
            utils::escape(&ngettext_f(
                "{num} vote",
                "{num} votes",
                poll.total_voter_count as u32,
                &[("num", &poll.total_voter_count.to_string())],
            ))
        };
        if let Some(bubble) = imp.bubble.borrow().clone() {
            bubble.set_label(footer);
        }
    }

    fn ensure_option_pool(&self, needed: usize) {
        let imp = self.imp();
        let current = imp.option_pool.borrow().len();
        if current >= needed {
            return;
        }
        let Some(options_box) = imp.options_box.borrow().clone() else {
            return;
        };

        let mut new_rows = Vec::with_capacity(needed - current);
        for pool_idx in current..needed {
            let status_icon = gtk::Image::builder()
                .visible(false)
                .valign(gtk::Align::Center)
                .build();

            let text_label = gtk::Label::builder()
                .use_markup(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.0)
                .hexpand(true)
                .build();

            let percent_label = gtk::Label::builder()
                .visible(false)
                .valign(gtk::Align::Center)
                .build();
            percent_label.add_css_class("caption");
            percent_label.add_css_class("numeric");
            percent_label.add_css_class("dim-label");

            let top_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(8)
                .build();
            top_box.append(&status_icon);
            top_box.append(&text_label);
            top_box.append(&percent_label);

            let progress_bar = gtk::ProgressBar::builder()
                .visible(false)
                .hexpand(true)
                .build();

            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(4)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(4)
                .build();
            row_box.append(&top_box);
            row_box.append(&progress_bar);

            let button = gtk::Button::builder().child(&row_box).build();
            button.add_css_class("poll-option");
            button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.on_option_clicked(pool_idx);
                }
            ));

            options_box.append(&button);
            new_rows.push(PollOptionRow {
                button,
                status_icon,
                text_label,
                percent_label,
                progress_bar,
                option_index: Cell::new(pool_idx as i32),
            });
        }
        imp.option_pool.borrow_mut().extend(new_rows);
    }

    fn on_option_clicked(&self, pool_idx: usize) {
        let imp = self.imp();
        let option_id = {
            let pool = imp.option_pool.borrow();
            let Some(row) = pool.get(pool_idx) else {
                return;
            };
            row.option_index.get()
        };

        let next_ids = {
            let state = imp.poll_state.borrow();
            if state.is_closed || (state.is_quiz && !state.chosen_ids.is_empty()) {
                return;
            }
            if state.allow_multiple {
                let mut ids = state.chosen_ids.clone();
                if let Some(pos) = ids.iter().position(|&id| id == option_id) {
                    ids.remove(pos);
                } else {
                    ids.push(option_id);
                }
                ids
            } else if state.chosen_ids.contains(&option_id) {
                Vec::new()
            } else {
                vec![option_id]
            }
        };

        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let message_id = message.id();

        utils::spawn(async move {
            if let Err(e) = chat.set_poll_answer(message_id, next_ids).await {
                log::warn!("Failed to set poll answer (msg={message_id}): {e:?}");
            }
        });
    }

    fn on_stop_poll_clicked(&self) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let message_id = message.id();

        utils::spawn(async move {
            if let Err(e) = chat.stop_poll(message_id).await {
                log::warn!("Failed to stop poll (msg={message_id}): {e:?}");
            }
        });
    }
}
