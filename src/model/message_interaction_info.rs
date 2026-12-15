use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::subclass::Signal;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReactionInfo {
    pub(crate) reaction_type: tdlib::enums::ReactionType,
    pub(crate) total_count: i32,
    pub(crate) is_chosen: bool,
}

impl ReactionInfo {
    pub(crate) fn from_td_reaction(reaction: &tdlib::types::MessageReaction) -> Self {
        Self {
            reaction_type: reaction.r#type.clone(),
            total_count: reaction.total_count,
            is_chosen: reaction.is_chosen,
        }
    }

    pub(crate) fn display_label(&self) -> String {
        MessageInteractionInfo::reaction_display_label(&self.reaction_type)
    }

    pub(crate) fn custom_emoji_id(&self) -> Option<i64> {
        match &self.reaction_type {
            tdlib::enums::ReactionType::CustomEmoji(data) => Some(data.custom_emoji_id),
            _ => None,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MessageInteractionInfo)]
    pub(crate) struct MessageInteractionInfo {
        #[property(get)]
        pub(super) reply_count: Cell<u32>,
        #[property(get)]
        pub(super) has_reactions: Cell<bool>,
        #[property(get)]
        pub(super) reactions_version: Cell<u64>,
        pub(super) are_tags: Cell<bool>,
        pub(super) reactions: RefCell<Vec<ReactionInfo>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageInteractionInfo {
        const NAME: &'static str = "MessageInteractionInfo";
        type Type = super::MessageInteractionInfo;
    }

    impl ObjectImpl for MessageInteractionInfo {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("reactions-changed").build()])
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageInteractionInfo(ObjectSubclass<imp::MessageInteractionInfo>);
}

impl From<Option<tdlib::types::MessageInteractionInfo>> for MessageInteractionInfo {
    fn from(interaction_info: Option<tdlib::types::MessageInteractionInfo>) -> Self {
        let obj: Self = glib::Object::new();
        let (reply_count, are_tags, reactions) = extract_parts(interaction_info);
        let imp = obj.imp();
        imp.reply_count.set(reply_count);
        imp.are_tags.set(are_tags);
        imp.has_reactions.set(!reactions.is_empty());
        imp.reactions.replace(reactions);
        obj
    }
}

impl MessageInteractionInfo {
    pub(crate) fn update(&self, interaction_info: Option<tdlib::types::MessageInteractionInfo>) {
        let (reply_count, are_tags, reactions) = extract_parts(interaction_info);
        self.set_reply_count(reply_count);
        self.set_reactions(are_tags, reactions);
    }

    pub(crate) fn reactions(&self) -> Vec<ReactionInfo> {
        self.imp().reactions.borrow().clone()
    }

    #[allow(dead_code)]
    pub(crate) fn are_tags(&self) -> bool {
        self.imp().are_tags.get()
    }

    pub(crate) fn connect_reactions_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("reactions-changed", false, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn reaction_display_label(reaction_type: &tdlib::enums::ReactionType) -> String {
        match reaction_type {
            tdlib::enums::ReactionType::Emoji(data) => data.emoji.clone(),
            tdlib::enums::ReactionType::CustomEmoji(_) => "✨".to_string(),
            tdlib::enums::ReactionType::Paid => "⭐".to_string(),
        }
    }

    fn set_reply_count(&self, reply_count: u32) {
        if self.reply_count() == reply_count {
            return;
        }
        self.imp().reply_count.set(reply_count);
        self.notify_reply_count()
    }

    fn set_reactions(&self, are_tags: bool, reactions: Vec<ReactionInfo>) {
        let imp = self.imp();
        let changed = {
            let current = imp.reactions.borrow();
            imp.are_tags.get() != are_tags || *current != reactions
        };
        if !changed {
            return;
        }

        let has_reactions = !reactions.is_empty();
        let prev_has_reactions = imp.has_reactions.replace(has_reactions);
        imp.are_tags.set(are_tags);
        imp.reactions.replace(reactions);
        imp.reactions_version
            .set(imp.reactions_version.get().wrapping_add(1));

        if prev_has_reactions != has_reactions {
            self.notify_has_reactions();
        }
        self.notify_reactions_version();
        self.emit_by_name::<()>("reactions-changed", &[]);
    }
}

fn extract_parts(
    interaction_info: Option<tdlib::types::MessageInteractionInfo>,
) -> (u32, bool, Vec<ReactionInfo>) {
    let Some(info) = interaction_info else {
        return (0, false, Vec::new());
    };
    let reply_count = info
        .reply_info
        .map(|reply_info| reply_info.reply_count.max(0) as u32)
        .unwrap_or(0);
    let (are_tags, reactions) = match info.reactions {
        Some(r) => (
            r.are_tags,
            r.reactions
                .iter()
                .map(ReactionInfo::from_td_reaction)
                .collect(),
        ),
        None => (false, Vec::new()),
    };
    (reply_count, are_tags, reactions)
}
