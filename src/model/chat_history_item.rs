use std::cell::{OnceCell, RefCell};
use std::sync::OnceLock;

use gettextrs::gettext;

use glib::prelude::*;
use glib::subclass::prelude::*;
use gtk::glib;

use crate::model;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "ChatHistoryItemType")]
pub(crate) enum ChatHistoryItemType {
    Message(model::Message),
    Album(Vec<model::Message>),
    DayDivider(glib::DateTime),
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryItem {
        pub(super) type_: OnceCell<ChatHistoryItemType>,
        pub(super) cached_day_divider: RefCell<Option<(i32, String)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryItem {
        const NAME: &'static str = "ChatHistoryItem";
        type Type = super::ChatHistoryItem;
    }

    impl ObjectImpl for ChatHistoryItem {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecBoxed::builder::<ChatHistoryItemType>("type")
                    .write_only()
                    .construct_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "type" => {
                    let type_ = value.get::<ChatHistoryItemType>().unwrap();
                    self.type_.set(type_).unwrap();
                }
                _ => unimplemented!(),
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryItem(ObjectSubclass<imp::ChatHistoryItem>);
}

impl ChatHistoryItem {
    pub(crate) fn for_message(message: model::Message) -> Self {
        let type_ = ChatHistoryItemType::Message(message);
        glib::Object::builder().property("type", type_).build()
    }

    pub(crate) fn for_album(messages: Vec<model::Message>) -> Self {
        let type_ = ChatHistoryItemType::Album(messages);
        glib::Object::builder().property("type", type_).build()
    }

    pub(crate) fn for_day_divider(day: glib::DateTime) -> Self {
        let type_ = ChatHistoryItemType::DayDivider(day);
        glib::Object::builder().property("type", type_).build()
    }

    pub(crate) fn type_(&self) -> &ChatHistoryItemType {
        self.imp().type_.get().unwrap()
    }

    pub(crate) fn message(&self) -> Option<&model::Message> {
        match self.type_() {
            ChatHistoryItemType::Message(message) => Some(message),
            ChatHistoryItemType::Album(messages) => messages.first(),
            ChatHistoryItemType::DayDivider(_) => None,
        }
    }

    pub(crate) fn album_messages(&self) -> Option<&[model::Message]> {
        if let ChatHistoryItemType::Album(messages) = self.type_() {
            Some(messages)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub(crate) fn contains_message_id(&self, message_id: i64) -> bool {
        match self.type_() {
            ChatHistoryItemType::Message(message) => message.id() == message_id,
            ChatHistoryItemType::Album(messages) => messages.iter().any(|m| m.id() == message_id),
            ChatHistoryItemType::DayDivider(_) => false,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn message_timestamp(&self) -> Option<glib::DateTime> {
        let message = self.message()?;
        glib::DateTime::from_unix_utc(message.date().into())
            .and_then(|t| t.to_local())
            .ok()
    }

    /// Returns the cached formatted `DayDivider` label for `current_year`.
    pub(crate) fn formatted_day_divider(&self, current_year: i32) -> Option<String> {
        let ChatHistoryItemType::DayDivider(date) = self.type_() else {
            return None;
        };

        let imp = self.imp();
        if let Some((year, formatted)) = imp.cached_day_divider.borrow().as_ref() {
            if *year == current_year {
                return Some(formatted.clone());
            }
        }

        let fmt = if date.year() == current_year {
            // Translators: This is a date format in the day divider without the year
            gettext("%B %e")
        } else {
            // Translators: This is a date format in the day divider with the year
            gettext("%B %e, %Y")
        };
        let formatted = date
            .format(&fmt)
            .map(|s| s.to_string())
            .unwrap_or_default();
        imp.cached_day_divider
            .replace(Some((current_year, formatted.clone())));
        Some(formatted)
    }
}
