//! Unified Tabler symbolic icon helpers with Telegram-style outline -> filled active pairs.

/// An outline/filled symbolic icon pair for active-state transitions (e.g. active tab / folder).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StatefulIcon {
    pub(crate) outline: &'static str,
    pub(crate) filled: &'static str,
}

impl StatefulIcon {
    pub(crate) const fn new(outline: &'static str, filled: &'static str) -> Self {
        Self { outline, filled }
    }

    pub(crate) const fn for_active(self, active: bool) -> &'static str {
        if active {
            self.filled
        } else {
            self.outline
        }
    }
}

/// Maps a TDLib chat folder icon name to a crisp Tabler (outline, filled) symbolic pair.
pub(crate) fn folder_icon_pair(icon_name: &str) -> StatefulIcon {
    match icon_name {
        "All" => StatefulIcon::new("tg-all-chats-symbolic", "tg-all-chats-filled-symbolic"),
        "Private" => StatefulIcon::new("tg-user-symbolic", "tg-user-filled-symbolic"),
        "Groups" => StatefulIcon::new("tg-users-symbolic", "tg-users-filled-symbolic"),
        "Channels" => StatefulIcon::new("tg-channels-symbolic", "tg-channels-filled-symbolic"),
        "Bots" => StatefulIcon::new("tg-bot-symbolic", "tg-bot-filled-symbolic"),
        "Unread" => StatefulIcon::new("tg-unread-symbolic", "tg-unread-filled-symbolic"),
        "Unmuted" => StatefulIcon::new("tg-bell-symbolic", "tg-bell-filled-symbolic"),
        "Favorite" => StatefulIcon::new("tg-star-symbolic", "tg-star-filled-symbolic"),
        "Love" | "Like" => StatefulIcon::new("tg-heart-symbolic", "tg-heart-filled-symbolic"),
        "Work" => StatefulIcon::new("tg-work-symbolic", "tg-work-filled-symbolic"),
        "Home" => StatefulIcon::new("tg-home-symbolic", "tg-home-filled-symbolic"),
        "Game" => StatefulIcon::new("tg-game-symbolic", "tg-game-filled-symbolic"),
        "Airplane" | "Travel" => StatefulIcon::new("tg-plane-symbolic", "tg-plane-filled-symbolic"),
        "Book" | "Study" => StatefulIcon::new("tg-book-symbolic", "tg-book-filled-symbolic"),
        "Crown" => StatefulIcon::new("tg-crown-symbolic", "tg-crown-filled-symbolic"),
        "Cat" => StatefulIcon::new("tg-paw-symbolic", "tg-paw-filled-symbolic"),
        "Flower" => StatefulIcon::new("tg-flower-symbolic", "tg-flower-filled-symbolic"),
        "Light" => StatefulIcon::new("tg-bulb-symbolic", "tg-bulb-filled-symbolic"),
        "Money" | "Trade" => StatefulIcon::new("tg-coin-symbolic", "tg-coin-filled-symbolic"),
        "Note" => StatefulIcon::new("tg-note-symbolic", "tg-note-filled-symbolic"),
        "Palette" => StatefulIcon::new("tg-palette-symbolic", "tg-palette-filled-symbolic"),
        "Party" => StatefulIcon::new("tg-party-symbolic", "tg-party-filled-symbolic"),
        "Sport" => StatefulIcon::new("tg-trophy-symbolic", "tg-trophy-filled-symbolic"),
        "Mask" => StatefulIcon::new("tg-mask-symbolic", "tg-mask-filled-symbolic"),
        "Setup" => StatefulIcon::new("tg-settings-symbolic", "tg-settings-filled-symbolic"),
        "Custom" | "" => StatefulIcon::new("tg-folder-symbolic", "tg-folder-filled-symbolic"),
        _ => StatefulIcon::new("tg-folder-symbolic", "tg-folder-filled-symbolic"),
    }
}

/// Maps a TDLib chat list + folder icon name to a crisp Tabler symbolic icon name,
/// switching between outline (inactive) and filled (active) just like Telegram.
pub(crate) fn chat_list_icon_name(
    list_type: Option<&tdlib::enums::ChatList>,
    folder_icon: Option<&str>,
    active: bool,
) -> &'static str {
    use tdlib::enums::ChatList;

    match list_type {
        Some(ChatList::Main) => folder_icon_pair("All").for_active(active),
        Some(ChatList::Archive) => "tg-archive-symbolic",
        Some(ChatList::Folder(_)) => {
            folder_icon_pair(folder_icon.unwrap_or_default()).for_active(active)
        }
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tdlib_folder_icons_have_distinct_outline_and_filled() {
        let names = [
            "All", "Private", "Groups", "Channels", "Bots", "Unread", "Unmuted", "Favorite",
            "Love", "Like", "Work", "Home", "Game", "Airplane", "Travel", "Book", "Study",
            "Crown", "Cat", "Flower", "Light", "Money", "Trade", "Note", "Palette", "Party",
            "Sport", "Mask", "Setup", "Custom", "",
        ];
        for name in names {
            let pair = folder_icon_pair(name);
            assert!(pair.outline.ends_with("-symbolic"), "{name} outline");
            assert!(pair.filled.ends_with("-filled-symbolic"), "{name} filled");
            assert_ne!(pair.outline, pair.filled, "{name} outline == filled");
        }
    }

    #[test]
    fn chat_list_main_switches_outline_to_filled() {
        assert_eq!(
            chat_list_icon_name(Some(&tdlib::enums::ChatList::Main), None, false),
            "tg-all-chats-symbolic"
        );
        assert_eq!(
            chat_list_icon_name(Some(&tdlib::enums::ChatList::Main), None, true),
            "tg-all-chats-filled-symbolic"
        );
    }
}
